package main

import (
	"context"
	"errors"
	"net"
	"net/netip"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestIsPublic(t *testing.T) {
	for _, address := range []string{
		"0.0.0.0", "0.1.2.3", "10.0.0.1", "100.64.0.1", "100.100.100.200", "100.127.255.255", "127.0.0.1", "127.8.8.8",
		"168.63.129.16", "169.254.169.254", "169.254.170.2", "172.16.0.1", "172.31.255.255", "192.0.0.192", "192.0.2.1",
		"192.88.99.1", "192.168.1.1", "198.18.0.1", "198.19.255.255", "198.51.100.7", "203.0.113.7", "224.0.0.1",
		"239.255.255.250", "240.0.0.1", "255.255.255.255",
		"::", "::1", "fe80::1", "fe80::1%eth0", "2606:4700::1111%eth0", "fc00::1", "fd00:ec2::254", "fd20:ce::254",
		"fec0::1", "ff02::1", "100::1", "5f00::1",
		"2001::1", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "2001:10::1", "2001:db8::1", "3fff::1",
		// An IPv4 address inside.
		"::127.0.0.1", "::ffff:127.0.0.1", "::ffff:10.0.0.1", "::ffff:a9fe:a9fe", "::ffff:0:127.0.0.1",
		"64:ff9b::7f00:1", "64:ff9b::1.1.1.1", "64:ff9b:1::a00:1", "2002:7f00:1::1", "2002:a9fe:a9fe::",
	} {
		if isPublic(netip.MustParseAddr(address)) {
			t.Errorf("%s is taken for public", address)
		}
	}
	for _, address := range []string{
		"1.1.1.1", "8.8.8.8", "93.184.215.14", "100.63.255.255", "100.128.0.1", "104.16.0.1", "172.15.0.1", "172.32.0.1",
		"192.0.1.1", "198.17.0.1", "198.20.0.1", "223.255.255.255", "::ffff:1.1.1.1",
		"2606:4700:4700::1111", "2001:4860:4860::8888", "2a00:1450:4001:81b::200e",
	} {
		if !isPublic(netip.MustParseAddr(address)) {
			t.Errorf("%s is not taken for public", address)
		}
	}
}

func TestOwnAddressesAreForbidden(t *testing.T) {
	own := ownAddresses()
	if len(own) == 0 {
		t.Fatal("this machine has no address")
	}
	g := newGuard("")
	for _, address := range own {
		if g.allowed(address) {
			t.Errorf("%s is this machine", address)
		}
	}
}

// listen returns a port of this machine and a count of the connections that reach it.
func listen(t *testing.T) (port uint16, arrivals chan net.Conn) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	arrivals = make(chan net.Conn, 100)
	go func() {
		for {
			conn, err := l.Accept()
			if err != nil {
				return
			}
			arrivals <- conn
		}
	}()
	t.Cleanup(func() { l.Close() })
	return uint16(l.Addr().(*net.TCPAddr).Port), arrivals
}

func names(table map[string][]string) func(context.Context, string) ([]netip.Addr, error) {
	return func(_ context.Context, name string) ([]netip.Addr, error) {
		var addrs []netip.Addr
		for _, address := range table[name] {
			addrs = append(addrs, netip.MustParseAddr(address))
		}
		if addrs == nil {
			return nil, errNoName
		}
		return addrs, nil
	}
}

func TestDialChecksTheAddressItConnectsTo(t *testing.T) {
	port, arrivals := listen(t)
	g := newGuard("net.example.com")
	g.timeout = time.Second
	g.resolve = names(map[string][]string{
		"rebound.example.com.": {"127.0.0.1"},
		"mapped.example.com.":  {"::ffff:127.0.0.1", "::1", "0.0.0.0", "::"},
	})
	for host, want := range map[string]error{
		"rebound.example.com":            errForbidden,
		"Rebound.Example.Com.":           errForbidden,
		"mapped.example.com":             errForbidden,
		"127.0.0.1":                      errForbidden,
		"::1":                            errForbidden,
		"::ffff:127.0.0.1":               errForbidden,
		"0.0.0.0":                        errForbidden,
		"localhost":                      errNoName,
		"localhost.":                     errNoName,
		"a.localhost":                    errForbidden,
		"metadata.google.internal":       errForbidden,
		"net.example.com":                errForbidden,
		"NET.example.com.":               errForbidden,
		"127.1":                          errNoName,
		"0x7f.0.0.1":                     errNoName,
		"0177.0.0.1":                     errNoName,
		"2130706433":                     errNoName,
		"[::1]":                          errNoName,
		"a..b":                           errNoName,
		"a b.example.com":                errNoName,
		"x@127.0.0.1":                    errNoName,
		"bücher.example.com":             errNoName,
		"nobody.example.com":             errNoName,
		strings.Repeat("a", 64) + ".com": errNoName,
	} {
		conn, err := g.dial(t.Context(), host, port)
		if conn != nil || !errors.Is(err, want) {
			t.Errorf("%q: %v, want %v", host, err, want)
		}
	}
	if len(arrivals) != 0 {
		t.Error("something got through")
	}

	// The same way in, with loopback allowed: the refusals above were the guard's.
	g.allowed = func(a netip.Addr) bool { return a.IsLoopback() }
	conn, err := g.dial(t.Context(), "rebound.example.com", port)
	if err != nil {
		t.Fatal(err)
	}
	conn.Close()
}

func TestDialTriesTheOtherAddresses(t *testing.T) {
	port, _ := listen(t)
	g := newGuard("")
	var tried []string
	g.allowed = func(a netip.Addr) bool {
		tried = append(tried, a.String())
		return a == netip.MustParseAddr("127.0.0.1")
	}
	g.resolve = names(map[string][]string{
		"two.example.com.":  {"::1", "10.0.0.1", "127.0.0.1"},
		"many.example.com.": {"10.0.0.1", "10.0.0.2", "10.0.0.3", "10.0.0.4", "127.0.0.1"},
	})
	conn, err := g.dial(t.Context(), "two.example.com", port)
	if err != nil {
		t.Fatal(err)
	}
	conn.Close()
	if !slices.Equal(tried, []string{"10.0.0.1", "127.0.0.1"}) {
		t.Errorf("tried %v", tried)
	}
	if _, err := g.dial(t.Context(), "many.example.com", port); !errors.Is(err, errForbidden) {
		t.Errorf("more than %d addresses were tried: %v", maxAddresses, err)
	}
}

func TestDialRefusesPortsBeforeItResolves(t *testing.T) {
	g := newGuard("")
	g.resolve = func(context.Context, string) ([]netip.Addr, error) {
		t.Error("the name was resolved")
		return nil, errNoName
	}
	for _, port := range []uint16{0, 23, 25, 445, 465, 587, 2525, 6379} {
		if _, err := g.dial(t.Context(), "example.com", port); !errors.Is(err, errForbidden) {
			t.Errorf("port %d: %v", port, err)
		}
	}
	for _, port := range []uint16{22, 80, 443, 993, 8080, 8443, 9418} {
		if !g.ports(port) {
			t.Errorf("port %d is refused", port)
		}
	}
}
