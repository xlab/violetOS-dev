package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"runtime"
	"strconv"
	"strings"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/coder/websocket"
)

type rig struct {
	*server
	url  string
	port uint16
	// Connections that reached the destination, a port of this machine.
	arrivals chan net.Conn
	stop     context.CancelFunc
}

// start runs the server with one destination, "host.example.com". Tests may change the limits.
func start(t *testing.T, change func(*limits)) *rig {
	t.Helper()
	port, arrivals := listen(t)
	l := defaultLimits()
	if change != nil {
		change(&l)
	}
	g := newGuard("")
	g.allowed = func(a netip.Addr) bool { return a.IsLoopback() }
	g.resolve = names(map[string][]string{"host.example.com.": {"127.0.0.1"}, "private.example.com.": {"10.0.0.1"}})
	s := &server{guard: g, clients: newClients(l, "", 0)}
	ctx, stop := context.WithCancel(context.Background())
	web := httptest.NewUnstartedServer(s.handler())
	web.Config.BaseContext = func(net.Listener) context.Context { return ctx }
	web.Config.ConnContext = limitPage
	web.Start()
	t.Cleanup(func() {
		stop()
		s.tunnels.Wait()
		web.Close()
		if left := s.clients.status().Open; left != 0 {
			t.Errorf("%d connections are still counted", left)
		}
	})
	return &rig{s, web.URL, port, arrivals, stop}
}

func (r *rig) upgrade(t *testing.T, host string, port uint16, long bool) (*websocket.Conn, *http.Response, error) {
	options := &websocket.DialOptions{HTTPHeader: http.Header{"X-Client": {"192.0.2.9"}}}
	if long {
		options.Subprotocols = []string{subprotocol}
	}
	url := fmt.Sprintf("%s/tcp?host=%s&port=%d", r.url, host, port)
	page, response, err := websocket.Dial(t.Context(), url, options)
	if page != nil {
		page.SetReadLimit(-1)
		t.Cleanup(func() { page.CloseNow() })
	}
	return page, response, err
}

// connect returns both ends of a tunnel.
func (r *rig) connect(t *testing.T, long bool) (*websocket.Conn, *net.TCPConn) {
	t.Helper()
	page, _, err := r.upgrade(t, "host.example.com", r.port, long)
	if err != nil {
		t.Fatal(err)
	}
	if long {
		if kind, answer := read(t, page); kind != websocket.MessageText || string(answer) != "open" {
			t.Fatalf("the first message is %q", answer)
		}
	}
	host := (<-r.arrivals).(*net.TCPConn)
	limitBuffers(host) // else its own kernel takes megabytes before a Write waits
	t.Cleanup(func() { host.Close() })
	return page, host
}

func read(t *testing.T, page *websocket.Conn) (websocket.MessageType, []byte) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	kind, message, err := page.Read(ctx)
	if err != nil {
		t.Fatal(err)
	}
	return kind, message
}

func write(t *testing.T, page *websocket.Conn, message []byte) {
	t.Helper()
	if err := page.Write(t.Context(), websocket.MessageBinary, message); err != nil {
		t.Fatal(err)
	}
}

func wantClose(t *testing.T, page *websocket.Conn, code websocket.StatusCode, reason string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	_, message, err := page.Read(ctx)
	var end websocket.CloseError
	if !errors.As(err, &end) || end.Code != code || end.Reason != reason {
		t.Fatalf("got %q, %v; want the close %d %q", message, err, code, reason)
	}
}

func bothForms(t *testing.T, test func(t *testing.T, long bool)) {
	for _, long := range []bool{false, true} {
		t.Run(map[bool]string{false: "short", true: "long"}[long], func(t *testing.T) { test(t, long) })
	}
}

func TestThePageEndsFirst(t *testing.T) {
	bothForms(t, func(t *testing.T, long bool) {
		page, host := start(t, nil).connect(t, long)
		write(t, page, []byte("GET /"))
		write(t, page, nil)
		if got, err := io.ReadAll(host); string(got) != "GET /" || err != nil {
			t.Fatalf("the host got %q, %v", got, err)
		}
		host.Write([]byte("answer"))
		host.Close()
		if _, got := read(t, page); string(got) != "answer" {
			t.Fatalf("the page got %q", got)
		}
		if kind, got := read(t, page); kind != websocket.MessageBinary || len(got) != 0 {
			t.Fatalf("the page got %q, not the end", got)
		}
		wantClose(t, page, websocket.StatusNormalClosure, "")
	})
}

func TestTheHostEndsFirst(t *testing.T) {
	bothForms(t, func(t *testing.T, long bool) {
		page, host := start(t, nil).connect(t, long)
		host.CloseWrite()
		if _, got := read(t, page); len(got) != 0 {
			t.Fatalf("the page got %q", got)
		}
		write(t, page, []byte("still "))
		write(t, page, []byte("here"))
		write(t, page, nil)
		if got, err := io.ReadAll(host); string(got) != "still here" || err != nil {
			t.Fatalf("the host got %q, %v", got, err)
		}
		wantClose(t, page, websocket.StatusNormalClosure, "")
	})
}

func TestWhatThePageSentArrivesWhenItClosesAtOnce(t *testing.T) {
	page, host := start(t, nil).connect(t, true)
	sent := bytes.Repeat([]byte("0123456789abcdef"), 4096)
	for range 8 {
		write(t, page, sent)
	}
	write(t, page, nil)
	page.Close(websocket.StatusNormalClosure, "")
	time.Sleep(100 * time.Millisecond)
	if got, err := io.ReadAll(host); len(got) != 8*len(sent) || err != nil {
		t.Fatalf("the host got %d bytes, %v", len(got), err)
	}
}

func TestABrokenEndIsNotAnEnd(t *testing.T) {
	bothForms(t, func(t *testing.T, long bool) {
		r := start(t, nil)
		page, host := r.connect(t, long)
		write(t, page, []byte("half a req"))
		io.ReadFull(host, make([]byte, 10))
		page.CloseNow()
		if _, err := host.Read(make([]byte, 1)); !errors.Is(err, syscall.ECONNRESET) {
			t.Errorf("the page went away and the host sees %v", err)
		}

		page, host = r.connect(t, long)
		host.SetLinger(0)
		host.Close()
		wantClose(t, page, websocket.StatusInternalError, "the other side reset it")
	})
}

func TestOutcomes(t *testing.T) {
	r := start(t, nil)
	closed, _ := net.Listen("tcp", "127.0.0.1:0")
	closedPort := uint16(closed.Addr().(*net.TCPAddr).Port)
	closed.Close()
	r.guard.timeout = 200 * time.Millisecond
	resolve := r.guard.resolve
	r.guard.resolve = func(ctx context.Context, name string) ([]netip.Addr, error) {
		if name == "slow.example.com." {
			<-ctx.Done()
			return nil, ctx.Err()
		}
		return resolve(ctx, name)
	}
	for _, test := range []struct {
		host    string
		port    uint16
		outcome string
		status  int
	}{
		{"host.example.com", closedPort, "refused", 502},
		{"host.example.com", 25, "forbidden", 403},
		{"private.example.com", 443, "forbidden", 403},
		{"169.254.169.254", 80, "forbidden", 403},
		{"nobody.example.com", 443, "no-name", 502},
		{"slow.example.com", 443, "timeout", 504},
	} {
		page, response, err := r.upgrade(t, test.host, test.port, false)
		if page != nil || err == nil || response.StatusCode != test.status {
			t.Errorf("%s:%d: %v, %v", test.host, test.port, response, err)
		} else if body, _ := io.ReadAll(response.Body); strings.TrimSpace(string(body)) != test.outcome {
			t.Errorf("%s:%d says %q", test.host, test.port, body)
		}
		page, _, err = r.upgrade(t, test.host, test.port, true)
		if err != nil {
			t.Fatal(err)
		}
		if kind, got := read(t, page); kind != websocket.MessageText || string(got) != test.outcome {
			t.Errorf("%s:%d says %q", test.host, test.port, got)
		}
		wantClose(t, page, websocket.StatusNormalClosure, "")
	}
	if len(r.arrivals) != 0 {
		t.Error("something got through")
	}
}

func TestTheUpgradeDoesNotWaitInTheLongForm(t *testing.T) {
	r := start(t, nil)
	resolved := make(chan struct{})
	r.guard.resolve = func(context.Context, string) ([]netip.Addr, error) {
		<-resolved
		return []netip.Addr{netip.MustParseAddr("127.0.0.1")}, nil
	}
	page, _, err := r.upgrade(t, "host.example.com", r.port, true)
	if err != nil {
		t.Fatal(err)
	}
	close(resolved)
	if _, got := read(t, page); string(got) != "open" {
		t.Errorf("then %q", got)
	}
}

func TestWhoMayConnect(t *testing.T) {
	r := start(t, nil)
	get := func(path string, header http.Header) int {
		request, _ := http.NewRequest("GET", r.url+path, nil)
		request.Header = header
		response, err := http.DefaultClient.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		response.Body.Close()
		return response.StatusCode
	}
	known := http.Header{"X-Client": {"192.0.2.9"}}
	for path, want := range map[string]int{
		"/tcp":                             400,
		"/tcp?host=example.com":            400,
		"/tcp?host=example.com&port=x":     400,
		"/tcp?host=example.com&port=-1":    400,
		"/tcp?host=example.com&port=65536": 400,
		"/tcp?port=80":                     400,
		"/":                                404, "/status": 200,
	} {
		if got := get(path, known); got != want {
			t.Errorf("%s: %d, want %d", path, got, want)
		}
	}
	if got := get("/tcp?host=host.example.com&port=80", nil); got != 403 {
		t.Errorf("without the Worker: %d", got)
	}
	r.devOrigins = []string{"http://127.0.0.1:7780"}
	if got := get("/tcp?host=host.example.com&port=80", known); got != 403 {
		t.Errorf("another origin in development: %d", got)
	}
	if got := get("/tcp", http.Header{"Origin": {"http://127.0.0.1:7780"}}); got != 400 {
		t.Errorf("the origin in development: %d", got)
	}
}

func TestBusy(t *testing.T) {
	r := start(t, func(l *limits) { l.open = 1 })
	first, _ := r.connect(t, true)
	if _, response, _ := r.upgrade(t, "host.example.com", r.port, false); response.StatusCode != 429 {
		t.Errorf("the second connection: %v", response.Status)
	}
	page, _, err := r.upgrade(t, "host.example.com", r.port, true)
	if err != nil {
		t.Fatal(err)
	}
	if _, got := read(t, page); string(got) != "busy" {
		t.Errorf("the second connection: %q", got)
	}
	first.CloseNow()
	for r.clients.status().Open > 0 {
		time.Sleep(time.Millisecond)
	}
	r.connect(t, true)
}

func TestIdleAndLife(t *testing.T) {
	bothForms(t, func(t *testing.T, long bool) {
		page, _ := start(t, func(l *limits) { l.idle = 100 * time.Millisecond }).connect(t, long)
		began := time.Now()
		for range 5 {
			time.Sleep(50 * time.Millisecond)
			write(t, page, []byte("."))
		}
		wantClose(t, page, websocket.StatusPolicyViolation, errIdle.Error())
		if d := time.Since(began); d < 300*time.Millisecond {
			t.Errorf("closed after %v though something was sent", d)
		}

		page, host := start(t, func(l *limits) { l.life = 200 * time.Millisecond }).connect(t, long)
		go func() {
			for {
				if _, err := host.Write([]byte(".")); err != nil {
					return
				}
				time.Sleep(10 * time.Millisecond)
			}
		}()
		for {
			ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
			_, _, err := page.Read(ctx)
			cancel()
			if err == nil {
				continue
			}
			if websocket.CloseStatus(err) != websocket.StatusPolicyViolation || !strings.Contains(err.Error(), errLife.Error()) {
				t.Error(err)
			}
			break
		}
	})
}

func TestKeepalive(t *testing.T) {
	r := start(t, func(l *limits) { l.keepalive, l.window, l.idle = 20*time.Millisecond, 3, 500*time.Millisecond })
	page, host := r.connect(t, true)
	quiet := func() {
		t.Helper()
		for range 3 {
			if kind, got := read(t, page); kind != websocket.MessageText || len(got) != 0 {
				t.Fatalf("got %q", got)
			}
		}
	}
	quiet()
	host.Write([]byte("abcdef"))
	if _, got := read(t, page); string(got) != "abc" {
		t.Fatalf("got %q", got)
	}
	quiet()

	page, _ = r.connect(t, false)
	wantClose(t, page, websocket.StatusPolicyViolation, errIdle.Error())
}

func TestStopping(t *testing.T) {
	bothForms(t, func(t *testing.T, long bool) {
		r := start(t, nil)
		page, host := r.connect(t, long)
		r.stop()
		wantClose(t, page, websocket.StatusGoingAway, errClosing.Error())
		if _, err := host.Read(make([]byte, 1)); !errors.Is(err, syscall.ECONNRESET) {
			t.Errorf("the host sees %v", err)
		}
	})
}

func TestNonsenseFromThePage(t *testing.T) {
	r := start(t, nil)
	for name, send := range map[string]func(*websocket.Conn) error{
		"more after the end": func(page *websocket.Conn) error {
			page.Write(t.Context(), websocket.MessageBinary, nil)
			return page.Write(t.Context(), websocket.MessageBinary, []byte("x"))
		},
		"read what was not sent": func(page *websocket.Conn) error {
			return page.Write(t.Context(), websocket.MessageText, []byte("1"))
		},
		"not a number": func(page *websocket.Conn) error {
			return page.Write(t.Context(), websocket.MessageText, []byte("open"))
		},
	} {
		t.Run(name, func(t *testing.T) {
			page, _ := r.connect(t, true)
			if err := send(page); err != nil {
				t.Fatal(err)
			}
			wantClose(t, page, websocket.StatusPolicyViolation, errProtocol.Error())
		})
	}
	page, _ := r.connect(t, false)
	page.Write(t.Context(), websocket.MessageText, []byte("1"))
	wantClose(t, page, websocket.StatusPolicyViolation, errProtocol.Error())

	page, _ = r.connect(t, true)
	page.Write(t.Context(), websocket.MessageBinary, make([]byte, 64*kib+1))
	if _, _, err := page.Read(t.Context()); websocket.CloseStatus(err) != websocket.StatusMessageTooBig {
		t.Errorf("a message of 64 KiB and one byte: %v", err)
	}
}

func TestSpeed(t *testing.T) {
	r := start(t, func(l *limits) { l.speed = rate{256 * kib, 1 * mib} })
	page, host := r.connect(t, false)
	go func() {
		host.Write(make([]byte, 768*kib))
		host.Close()
	}()
	began := time.Now()
	for {
		if _, got := read(t, page); len(got) == 0 {
			break
		}
	}
	if d := time.Since(began); d < 450*time.Millisecond || d > 2*time.Second {
		t.Errorf("768 KiB at 1 MiB/s, 256 KiB of it at once, took %v", d)
	}
}

const big = 48 * mib

// pour writes `big` bytes in no pattern and closes w if it can. It returns how many went out so far, and their hash.
func pour(w io.Writer) (written func() int64, sum chan [32]byte) {
	count := &counter{w: w}
	sum = make(chan [32]byte, 1)
	go func() {
		hash := sha256.New()
		random := rand.NewChaCha8([32]byte{7})
		if _, err := io.CopyN(io.MultiWriter(count, hash), random, big); err == nil {
			sum <- [32]byte(hash.Sum(nil))
		}
		if c, ok := w.(io.Closer); ok {
			c.Close()
		}
	}()
	return count.n.Load, sum
}

func stalled(t *testing.T, written func() int64) int64 {
	t.Helper()
	for before := int64(-1); ; time.Sleep(200 * time.Millisecond) {
		now := written()
		if now == before {
			return now
		}
		before = now
	}
}

func heap() uint64 {
	var m runtime.MemStats
	runtime.GC()
	runtime.ReadMemStats(&m)
	return m.HeapAlloc
}

func fast(l *limits) { l.speed = rate{gib, gib} }

// A page that does not say that it reads stops the host, although its WebSocket takes everything.
func TestAPageThatDoesNotReadStopsTheHost(t *testing.T) {
	page, host := start(t, fast).connect(t, true)
	before := heap()
	written, sum := pour(host)
	hash := sha256.New()
	unread, total := 0, 0
	arrived := make(chan []byte)
	go func() {
		defer close(arrived)
		for {
			kind, message, err := page.Read(t.Context())
			if err != nil || len(message) == 0 && kind == websocket.MessageBinary {
				return
			}
			arrived <- message
		}
	}()
	for quiet := false; !quiet; {
		select {
		case message := <-arrived:
			unread += len(message)
			hash.Write(message)
		case <-time.After(500 * time.Millisecond):
			quiet = true
		}
	}
	if unread != 1*mib {
		t.Errorf("%d bytes came to a page that read none", unread)
	}
	if n := written(); n > 1*mib+1*mib {
		t.Errorf("the host could send %d bytes", n)
	}
	if grown := int64(heap()) - int64(before); grown > 2*mib {
		t.Errorf("the heap grew by %d bytes", grown)
	}

	total = unread
	for {
		if err := page.Write(t.Context(), websocket.MessageText, []byte(strconv.Itoa(unread))); err != nil {
			t.Fatal(err)
		}
		message, more := <-arrived
		if !more {
			break
		}
		unread = len(message)
		total += unread
		hash.Write(message)
	}
	if total != big || [32]byte(hash.Sum(nil)) != <-sum {
		t.Errorf("%d bytes came, not the ones that were sent", total)
	}
}

// Without the count it is the WebSocket's own connection that is full.
func TestAFullWebSocketStopsTheHost(t *testing.T) {
	page, host := start(t, fast).connect(t, false)
	before := heap()
	written, sum := pour(host)
	if n := stalled(t, written); n > 8*mib {
		t.Errorf("the host could send %d bytes", n)
	}
	if grown := int64(heap()) - int64(before); grown > 2*mib {
		t.Errorf("the heap grew by %d bytes", grown)
	}
	hash := sha256.New()
	for {
		_, message := read(t, page)
		if len(message) == 0 {
			break
		}
		hash.Write(message)
	}
	if [32]byte(hash.Sum(nil)) != <-sum {
		t.Error("other bytes came than were sent")
	}
}

func TestAHostThatDoesNotReadStopsThePage(t *testing.T) {
	page, host := start(t, fast).connect(t, true)
	before := heap()
	written, sum := pour(writer(func(b []byte) (int, error) {
		return len(b), page.Write(t.Context(), websocket.MessageBinary, b)
	}))
	if n := stalled(t, written); n > 8*mib {
		t.Errorf("the page could send %d bytes", n)
	}
	if grown := int64(heap()) - int64(before); grown > 2*mib {
		t.Errorf("the heap grew by %d bytes", grown)
	}
	hash := sha256.New()
	if n, err := io.CopyN(hash, host, big); n != big || [32]byte(hash.Sum(nil)) != <-sum {
		t.Errorf("%d bytes came, %v, not the ones that were sent", n, err)
	}
}

// Both directions at once, many times, for the race detector.
func TestManyAtOnce(t *testing.T) {
	r := start(t, fast)
	done := make(chan error)
	for i := range 30 {
		page, host := r.connect(t, i%2 == 0)
		go func() {
			io.Copy(host, host)
			host.Close()
		}()
		go func() {
			sent := bytes.Repeat([]byte{byte(i)}, 300*kib)
			go func() {
				for at := 0; at < len(sent); at += 8 * kib {
					page.Write(t.Context(), websocket.MessageBinary, sent[at:min(at+8*kib, len(sent))])
				}
				page.Write(t.Context(), websocket.MessageBinary, nil)
			}()
			var got []byte
			for {
				_, message, err := page.Read(t.Context())
				if err != nil || len(message) == 0 {
					if !bytes.Equal(got, sent) {
						err = fmt.Errorf("%d bytes came back, %w", len(got), err)
					}
					done <- err
					return
				}
				got = append(got, message...)
			}
		}()
	}
	for range 30 {
		if err := <-done; err != nil {
			t.Error(err)
		}
	}
}

type writer func([]byte) (int, error)

func (w writer) Write(b []byte) (int, error) { return w(b) }

type counter struct {
	w io.Writer
	n atomic.Int64
}

func (c *counter) Write(b []byte) (int, error) {
	n, err := c.w.Write(b)
	c.n.Add(int64(n))
	return n, err
}
