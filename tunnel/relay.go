package main

import (
	"context"
	"errors"
	"io"
	"math"
	"net"
	"os"
	"strconv"
	"sync"
	"sync/atomic"
	"time"

	"github.com/coder/websocket"
)

const (
	chunk = 32 * kib
	// What the kernel may hold for a socket in one direction. Left alone this grows to megabytes, and every slow reader
	// would cost that much.
	socketBuffer = 128 * kib
)

var (
	errIdle     = errors.New("nothing was sent for too long")
	errLife     = errors.New("it was open for too long")
	errDay      = errors.New("this tunnel carried too much today")
	errClosing  = errors.New("this tunnel is restarting")
	errProtocol = errors.New("the page sent something that makes no sense")
)

// tunnel joins a page's WebSocket and a TCP connection. Each direction reads only when it has written what it read
// before, so a slow reader stops the sender by way of TCP.
type tunnel struct {
	page   *websocket.Conn
	tcp    *net.TCPConn
	client *client
	limits limits
	idle   *time.Timer
	// Closed when the page has sent all it wants to send.
	pageEnded chan struct{}
	// Closed when the tunnel ends, for whoever sleeps.
	over chan struct{}

	// A browser takes in what comes whether the page reads it or not. So the page says what it has read, and at most
	// limits.window bytes are on their way to it. In the short form there is no such count.
	long   bool
	window atomic.Int64
	opened chan struct{}
}

func newTunnel(page *websocket.Conn, tcp *net.TCPConn, c *client, long bool) *tunnel {
	limitBuffers(tcp)
	t := &tunnel{
		page:      page,
		tcp:       tcp,
		client:    c,
		limits:    c.all.limits,
		idle:      time.NewTimer(c.all.limits.idle),
		pageEnded: make(chan struct{}),
		over:      make(chan struct{}),
		long:      long,
		opened:    make(chan struct{}, 1),
	}
	t.window.Store(math.MaxInt64)
	if long {
		t.window.Store(t.limits.window)
	}
	return t
}

func limitBuffers(tcp *net.TCPConn) {
	_ = tcp.SetReadBuffer(socketBuffer)
	_ = tcp.SetWriteBuffer(socketBuffer)
}

// run returns when both sockets are closed. `closing` ends when the program does.
func (t *tunnel) run(closing context.Context) {
	// Cancelling this would close the WebSocket without a last word, so it comes last.
	ctx, cancel := context.WithCancel(context.Background())
	var both sync.WaitGroup
	hostEnded, pageGone := make(chan error, 1), make(chan error, 1)
	both.Go(func() { hostEnded <- t.toPage(ctx) })
	both.Go(func() { pageGone <- t.toHost(ctx) })

	err := t.wait(closing, hostEnded, pageGone)
	close(t.over)
	t.idle.Stop()
	select {
	case <-t.pageEnded:
	default:
		// The page did not say that this was all, so the other side must not take it for all: a reset, not an end.
		_ = t.tcp.SetLinger(0)
	}
	_ = t.tcp.Close()
	_ = t.page.Close(closeCode(err), closeReason(err))
	cancel()
	both.Wait()
}

// wait returns nil when both sides have sent all they want to send.
func (t *tunnel) wait(closing context.Context, hostEnded, pageGone <-chan error) error {
	life := time.NewTimer(t.limits.life)
	defer life.Stop()
	pageEnded := t.pageEnded
	for hostEnded != nil || pageEnded != nil {
		select {
		case err := <-hostEnded:
			if err != nil {
				return err
			}
			hostEnded = nil
		case <-pageEnded:
			pageEnded = nil
		case err := <-pageGone:
			return err
		case <-t.idle.C:
			return errIdle
		case <-life.C:
			return errLife
		case <-closing.Done():
			return errClosing
		}
	}
	return nil
}

// toPage returns nil when the other side has ended and the page knows.
func (t *tunnel) toPage(ctx context.Context) error {
	buf := make([]byte, chunk)
	for {
		room, err := t.room(ctx)
		if err != nil {
			return err
		}
		_ = t.tcp.SetReadDeadline(time.Now().Add(t.limits.keepalive))
		n, err := t.tcp.Read(buf[:room])
		if n > 0 {
			t.window.Add(-int64(n))
			if err := t.page.Write(ctx, websocket.MessageBinary, buf[:n]); err != nil {
				return err
			}
			if err := t.carried(n); err != nil {
				return err
			}
		}
		switch {
		case err == io.EOF:
			return t.page.Write(ctx, websocket.MessageBinary, nil)
		case errors.Is(err, os.ErrDeadlineExceeded):
			err = t.stayAlive(ctx)
		}
		if err != nil {
			return err
		}
	}
}

// room waits until the page has read enough to be sent more.
func (t *tunnel) room(ctx context.Context) (int64, error) {
	for {
		if window := t.window.Load(); window > 0 {
			return min(window, chunk), nil
		}
		select {
		case <-t.opened:
		case <-time.After(t.limits.keepalive):
			if err := t.stayAlive(ctx); err != nil {
				return 0, err
			}
		case <-t.over:
			return 0, io.ErrClosedPipe
		}
	}
}

func (t *tunnel) stayAlive(ctx context.Context) error {
	if !t.long {
		return nil
	}
	return t.page.Write(ctx, websocket.MessageText, nil)
}

// toHost goes on after the page's last byte, to notice when the page closes. It never returns nil.
func (t *tunnel) toHost(ctx context.Context) error {
	buf := make([]byte, chunk)
	ended := false
	for {
		kind, message, err := t.page.Reader(ctx)
		if err != nil {
			return err
		}
		if kind == websocket.MessageText {
			if err := t.pageRead(message); err != nil {
				return err
			}
			continue
		}
		if ended {
			return errProtocol
		}
		length := 0
		for err == nil {
			var n int
			if n, err = message.Read(buf); n == 0 {
				continue
			}
			length += n
			if _, err := t.tcp.Write(buf[:n]); err != nil {
				return err
			}
			if err := t.carried(n); err != nil {
				return err
			}
		}
		if err != io.EOF {
			return err
		}
		if length == 0 {
			if err := t.tcp.CloseWrite(); err != nil {
				return err
			}
			ended = true
			close(t.pageEnded)
		}
	}
}

// pageRead takes the page's count of bytes that it has read since the last one.
func (t *tunnel) pageRead(message io.Reader) error {
	text, err := io.ReadAll(message)
	if err != nil {
		return err
	}
	n, err := strconv.ParseInt(string(text), 10, 64)
	if !t.long || err != nil || n <= 0 || n > t.limits.window-t.window.Load() {
		return errProtocol
	}
	t.window.Add(n)
	select {
	case t.opened <- struct{}{}:
	default:
	}
	return nil
}

// carried counts bytes, and sleeps when they were too many.
func (t *tunnel) carried(n int) error {
	t.idle.Reset(t.limits.idle)
	wait, ok := t.client.moved(n)
	if !ok {
		return errDay
	}
	if wait == 0 {
		return nil
	}
	select {
	case <-time.After(wait):
		return nil
	case <-t.over:
		return io.ErrClosedPipe
	}
}

func closeCode(err error) websocket.StatusCode {
	switch err {
	case nil:
		return websocket.StatusNormalClosure
	case errClosing:
		return websocket.StatusGoingAway
	case errIdle, errLife, errDay, errProtocol:
		return websocket.StatusPolicyViolation
	default:
		return websocket.StatusInternalError
	}
}

// closeReason is what the page's log shows. Errors of the network carry addresses of this machine, which are nobody's
// business.
func closeReason(err error) string {
	switch err {
	case nil:
		return ""
	case errIdle, errLife, errDay, errClosing, errProtocol:
		return err.Error()
	default:
		return "the other side reset it"
	}
}
