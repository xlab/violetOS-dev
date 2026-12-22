package main

import (
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/netip"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"

	"github.com/coder/websocket"
)

// A page that offers this subprotocol gets the longer form of the protocol (docs/network.md): the upgrade does not
// wait for the connection, the first message says what became of it, and the page says how much it has read.
const subprotocol = "violet-tcp"

// What a connection can come to, and the HTTP status of the short form.
var outcomes = map[string]int{
	"open":        http.StatusSwitchingProtocols,
	"busy":        http.StatusTooManyRequests,
	"forbidden":   http.StatusForbidden,
	"no-name":     http.StatusBadGateway,
	"refused":     http.StatusBadGateway,
	"timeout":     http.StatusGatewayTimeout,
	"unreachable": http.StatusBadGateway,
}

type server struct {
	guard   *guard
	clients *clients
	// Pages that may connect without the Worker in between, for development. The Worker checks origins otherwise.
	devOrigins []string
	tunnels    sync.WaitGroup
}

func (s *server) handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /status", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(s.clients.status())
	})
	mux.HandleFunc("GET /tcp", s.serveTCP)
	return mux
}

func (s *server) serveTCP(w http.ResponseWriter, r *http.Request) {
	s.tunnels.Add(1)
	defer s.tunnels.Done()
	key := s.client(r)
	if key == "" {
		http.Error(w, "not from here", http.StatusForbidden)
		return
	}
	host := r.URL.Query().Get("host")
	port, err := strconv.ParseUint(r.URL.Query().Get("port"), 10, 16)
	if err != nil || host == "" {
		http.Error(w, "host and port are missing", http.StatusBadRequest)
		return
	}
	var page *websocket.Conn
	long := offers(r, subprotocol)
	if long {
		if page = s.accept(w, r); page == nil {
			return
		}
		defer page.CloseNow()
	}
	c, outcome := s.clients.enter(key, uint16(port)), "busy"
	var tcp *net.TCPConn
	if c != nil {
		defer c.leave()
		if tcp, err = s.guard.dial(r.Context(), host, uint16(port)); err == nil {
			defer tcp.Close()
		}
		if outcome = outcomeOf(err); err != nil {
			c.failed(outcome, uint16(port))
		}
	}
	if long {
		// Not the request's context: when that ends the socket would close without the reason.
		ctx, cancel := context.WithTimeout(context.Background(), dialTimeout)
		defer cancel()
		if page.Write(ctx, websocket.MessageText, []byte(outcome)) != nil {
			return
		}
	} else if tcp != nil {
		if page = s.accept(w, r); page == nil {
			return
		}
		defer page.CloseNow()
	} else {
		http.Error(w, outcome, outcomes[outcome])
	}
	if tcp == nil {
		if long {
			_ = page.Close(websocket.StatusNormalClosure, "")
		}
		return
	}
	newTunnel(page, tcp, c, long).run(r.Context())
}

// client names who is counted: the address that the Worker found, or in development the peer's own.
func (s *server) client(r *http.Request) string {
	if len(s.devOrigins) == 0 {
		return r.Header.Get("X-Client")
	}
	if !slices.Contains(s.devOrigins, r.Header.Get("Origin")) {
		return ""
	}
	peer, _ := netip.ParseAddrPort(r.RemoteAddr)
	return peer.Addr().String()
}

// accept answers the request itself when it is no proper upgrade.
func (s *server) accept(w http.ResponseWriter, r *http.Request) *websocket.Conn {
	page, err := websocket.Accept(w, r, &websocket.AcceptOptions{
		Subprotocols:       []string{subprotocol},
		InsecureSkipVerify: true, // the origin was checked
	})
	if err != nil {
		return nil
	}
	page.SetReadLimit(s.clients.limits.message)
	return page
}

// limitPage has the form of http.Server.ConnContext.
func limitPage(ctx context.Context, conn net.Conn) context.Context {
	if tcp, ok := conn.(*net.TCPConn); ok {
		limitBuffers(tcp)
	}
	return ctx
}

func offers(r *http.Request, protocol string) bool {
	for _, header := range r.Header.Values("Sec-WebSocket-Protocol") {
		for offer := range strings.SplitSeq(header, ",") {
			if strings.TrimSpace(offer) == protocol {
				return true
			}
		}
	}
	return false
}

func outcomeOf(err error) string {
	var timeout net.Error
	switch {
	case err == nil:
		return "open"
	case errors.Is(err, errForbidden):
		return "forbidden"
	case errors.Is(err, errNoName):
		return "no-name"
	case errors.Is(err, syscall.ECONNREFUSED):
		return "refused"
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &timeout) && timeout.Timeout():
		return "timeout"
	default:
		return "unreachable"
	}
}
