package main

import (
	"context"
	"errors"
	"log/slog"
	"net"
	"net/netip"
	"slices"
	"strings"
	"syscall"
	"time"
)

var (
	errForbidden = errors.New("forbidden")
	errNoName    = errors.New("no such name")
)

// Special-purpose blocks of the IPv4 registry (RFC 6890) and what clouds put in the public space.
var forbidden4 = prefixes(
	"0.0.0.0/8",        // this network; Linux takes 0.0.0.0 for itself
	"10.0.0.0/8",       // private
	"100.64.0.0/10",    // carrier-grade NAT, and Alibaba's metadata service
	"127.0.0.0/8",      // loopback
	"168.63.129.16/32", // Azure's host
	"169.254.0.0/16",   // link-local, and the metadata service of most clouds
	"172.16.0.0/12",    // private
	"192.0.0.0/24",     // protocol assignments, and Oracle's metadata service
	"192.0.2.0/24",     // documentation
	"192.88.99.0/24",   // 6to4 relays
	"192.168.0.0/16",   // private
	"198.18.0.0/15",    // benchmarks; the phone's stand-ins for names
	"198.51.100.0/24",  // documentation
	"203.0.113.0/24",   // documentation
	"224.0.0.0/3",      // multicast, reserved, broadcast
)

// Of IPv6 only 2000::/3 is given out to hosts. That leaves out loopback, unspecified, link-local, private,
// multicast, IPv4-compatible and NAT64 addresses. These are the exceptions within it.
var (
	global6    = netip.MustParsePrefix("2000::/3")
	forbidden6 = prefixes(
		"2001::/23",     // protocol assignments: Teredo carries an IPv4 address, ORCHID is no address
		"2001:db8::/32", // documentation
		"2002::/16",     // 6to4 carries an IPv4 address
		"3fff::/20",     // documentation
	)
)

// Names that only mean something inside a network. The address is what counts, but there is no reason to ask for
// these.
var localSuffixes = []string{"localhost", "local", "internal", "intranet", "lan", "home", "corp", "home.arpa"}

// Ports that an open relay is wanted for and a phone is not.
var forbiddenPorts = []uint16{
	0,
	7, 9, 13, 17, 19, // echo, discard, daytime, qotd, chargen
	23, 2323, // telnet: worms
	25, 465, 587, 2525, // sending mail
	111, 135, 137, 138, 139, 445, // RPC and Windows shares: worms
	512, 513, 514, // rexec, rlogin, rsh
	515, 631, 9100, // printers
	1433, 1434, 3306, 5432, 6379, 9200, 11211, 27017, // databases
	2375, 2376, 5555, 7547, // Docker, Android's debugger, routers' remote control
	3389, 5900, // remote desktops
	6881, 6882, 6883, 6884, 6885, 6886, 6887, 6888, 6889, 6969, // BitTorrent
}

const (
	dialTimeout = 10 * time.Second
	// A name may have hundreds of addresses, which would make one request knock on hundreds of doors.
	maxAddresses = 4
)

// guard decides where connections may go. Tests replace its fields.
type guard struct {
	allowed func(netip.Addr) bool
	ports   func(uint16) bool
	resolve func(ctx context.Context, name string) ([]netip.Addr, error)
	// The name this service itself is reached by, or "".
	ownName string
	timeout time.Duration
}

func newGuard(ownName string) *guard {
	own := ownAddresses()
	return &guard{
		allowed: func(addr netip.Addr) bool { return isPublic(addr) && !slices.Contains(own, addr.Unmap()) },
		ports:   func(port uint16) bool { return !slices.Contains(forbiddenPorts, port) },
		resolve: resolve,
		ownName: strings.ToLower(ownName),
		timeout: dialTimeout,
	}
}

// isPublic says whether an address can belong to a host on the internet.
func isPublic(addr netip.Addr) bool {
	addr = addr.Unmap()
	within := func(p netip.Prefix) bool { return p.Contains(addr) }
	if addr.Is4() {
		return !slices.ContainsFunc(forbidden4, within)
	}
	return addr.Zone() == "" && global6.Contains(addr) && !slices.ContainsFunc(forbidden6, within)
}

// ownAddresses matters where this machine has a public address: whoever reaches this service directly, and not
// through the Worker, can claim to be any client.
func ownAddresses() (own []netip.Addr) {
	addrs, err := net.InterfaceAddrs()
	if err != nil {
		slog.Warn("own addresses are not known", "error", err.Error())
	}
	for _, addr := range addrs {
		if p, err := netip.ParsePrefix(addr.String()); err == nil {
			own = append(own, p.Addr().Unmap())
		}
	}
	return own
}

// dial connects to a public host. The error is errForbidden, errNoName or the network's.
func (g *guard) dial(ctx context.Context, host string, port uint16) (*net.TCPConn, error) {
	if !g.ports(port) {
		return nil, errForbidden
	}
	ctx, cancel := context.WithTimeout(ctx, g.timeout)
	defer cancel()
	addrs, err := g.addresses(ctx, host)
	if err != nil {
		return nil, err
	}
	dialer := net.Dialer{
		// Called with the address of the socket just before it connects: nothing is resolved after this.
		ControlContext: func(_ context.Context, _, address string, _ syscall.RawConn) error {
			to, err := netip.ParseAddrPort(address)
			if err != nil || !g.allowed(to.Addr()) {
				return errForbidden
			}
			return nil
		},
	}
	failure := errForbidden
	for i, addr := range addrs {
		deadline, _ := ctx.Deadline()
		share := time.Until(deadline) / time.Duration(len(addrs)-i)
		attempt, cancel := context.WithTimeout(ctx, share)
		conn, err := dialer.DialContext(attempt, "tcp", netip.AddrPortFrom(addr.Unmap(), port).String())
		cancel()
		if err == nil {
			return conn.(*net.TCPConn), nil
		}
		if !errors.Is(err, errForbidden) {
			failure = err
		}
	}
	return nil, failure
}

func (g *guard) addresses(ctx context.Context, host string) ([]netip.Addr, error) {
	if addr, err := netip.ParseAddr(host); err == nil {
		return []netip.Addr{addr}, nil
	}
	name := strings.ToLower(strings.TrimSuffix(host, "."))
	if !isName(name) {
		return nil, errNoName
	}
	if name == g.ownName || slices.ContainsFunc(localSuffixes, func(suffix string) bool {
		return name == suffix || strings.HasSuffix(name, "."+suffix)
	}) {
		return nil, errForbidden
	}
	// The last dot keeps the resolver from trying the name within the domains of this machine.
	addrs, err := g.resolve(ctx, name+".")
	if err != nil {
		return nil, err
	}
	// IPv4 first: not every machine has a way out by IPv6.
	slices.SortStableFunc(addrs, func(a, b netip.Addr) int { return a.Unmap().BitLen() - b.Unmap().BitLen() })
	return addrs[:min(len(addrs), maxAddresses)], nil
}

func resolve(ctx context.Context, name string) ([]netip.Addr, error) {
	addrs, err := net.DefaultResolver.LookupNetIP(ctx, "ip", name)
	if e, ok := errors.AsType[*net.DNSError](err); ok && e.IsNotFound {
		return nil, errNoName
	}
	return addrs, err
}

// isName takes full host names only. A last label that starts with a digit would be an address in one of the old
// spellings, such as 127.1 or 0x7f.1, which some resolver might understand.
func isName(name string) bool {
	labels := strings.Split(name, ".")
	if len(name) > 253 || len(labels) < 2 {
		return false
	}
	for _, label := range labels {
		if label == "" || len(label) > 63 || strings.Trim(label, "abcdefghijklmnopqrstuvwxyz0123456789-_") != "" {
			return false
		}
	}
	last := labels[len(labels)-1]
	return last[0] < '0' || last[0] > '9'
}

func prefixes(list ...string) []netip.Prefix {
	parsed := make([]netip.Prefix, len(list))
	for i, p := range list {
		parsed[i] = netip.MustParsePrefix(p)
	}
	return parsed
}
