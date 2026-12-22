package main

import (
	"testing"
	"time"
)

// at gives clients a clock that a test moves.
func at(all *clients) func(time.Duration) {
	now := time.Date(2026, 12, 22, 12, 0, 0, 0, time.UTC)
	all.now = func() time.Time { return now }
	all.connects.at = now
	return func(d time.Duration) { now = now.Add(d) }
}

func enter(t *testing.T, all *clients, key string, port uint16, times int) (entered []*client) {
	t.Helper()
	for range times {
		if c := all.enter(key, port); c != nil {
			entered = append(entered, c)
		}
	}
	return entered
}

func TestOpenConnections(t *testing.T) {
	all := newClients(defaultLimits(), "", 0)
	at(all)
	mine := enter(t, all, "a", 443, 41)
	if len(mine) != 40 {
		t.Fatalf("%d connections at once", len(mine))
	}
	if len(enter(t, all, "b", 443, 1)) != 1 {
		t.Error("one client's limit is another's")
	}
	mine[0].leave()
	if len(enter(t, all, "a", 443, 2)) != 1 {
		t.Error("a closed connection still counts")
	}

	all.limits.allOpen = 45
	if n := len(enter(t, all, "c", 443, 10)); n != 4 {
		t.Errorf("%d connections past the limit of all", n-4)
	}
}

func TestNewConnections(t *testing.T) {
	l := defaultLimits()
	all := newClients(l, "", 0)
	pass := at(all)
	connect := func(key string, port uint16, times int) int {
		entered := enter(t, all, key, port, times)
		for _, c := range entered {
			c.leave()
		}
		return len(entered)
	}
	for range 4 {
		connect("a", 443, 40)
	}
	if n := connect("a", 443, 10); n != 0 {
		t.Errorf("%d connections after 160", n)
	}
	pass(3 * time.Second)
	if n := connect("a", 443, 10); n != 6 {
		t.Errorf("%d connections in 3 seconds", n)
	}
	if n := connect("b", 22, 40); n != 10 {
		t.Errorf("%d connections to SSH at once", n)
	}

	c := all.enter("c", 443)
	c.leave()
	for range 30 {
		c.failed("refused", 443)
	}
	if n := connect("c", 443, 40); n != 29 {
		t.Errorf("%d connections after 30 that failed", n)
	}

	pass(time.Hour)
	entered := 0
	for key := range 400 {
		entered += connect(string(rune('A'+key)), 443, 1)
	}
	if entered != int(l.allConnects.size) {
		t.Errorf("%d new connections of all at once", entered)
	}
}

func TestBytes(t *testing.T) {
	l := defaultLimits()
	l.perDay = 5 * gib
	all := newClients(l, "2026-12-22", 1*gib)
	pass := at(all)
	c := all.enter("a", 443)
	if wait, ok := c.moved(4 * mib); wait != 0 || !ok {
		t.Errorf("4 MiB wait %v", wait)
	}
	if wait, _ := c.moved(8 * mib); wait != 2*time.Second {
		t.Errorf("8 MiB more wait %v", wait)
	}
	pass(time.Minute)
	c.moved(1*gib - 12*mib)
	pass(10 * time.Minute)
	// The gigabyte is used up, but 41 MiB came back in 11 minutes.
	if wait, _ := c.moved(40 * mib); wait > 9*time.Second {
		t.Errorf("within the quota wait %v", wait)
	}
	pass(10 * time.Second)
	if wait, _ := c.moved(4 * mib); wait < 5*time.Second || wait > 65*time.Second {
		t.Errorf("4 MiB past the quota wait %v", wait)
	}

	if _, ok := c.moved(4 * gib); !ok {
		t.Error("ended before the day's limit")
	}
	if _, ok := c.moved(1); ok {
		t.Error("goes on after the day's limit")
	}
	if all.enter("b", 443) != nil {
		t.Error("a new connection after the day's limit")
	}
	pass(12 * time.Hour)
	if got := all.status(); got.Day != "2026-12-23" || got.Bytes != 0 || got.Open != 1 {
		t.Errorf("the next day: %+v", got)
	}
	if all.enter("b", 443) == nil {
		t.Error("no connection on the next day")
	}
}

func TestSweepForgets(t *testing.T) {
	all := newClients(defaultLimits(), "", 0)
	pass := at(all)
	open, closed, used := all.enter("open", 443), all.enter("closed", 443), all.enter("used", 443)
	closed.leave()
	used.moved(64 * mib)
	used.leave()
	all.sweep()
	if len(all.byKey) != 3 {
		t.Error("a client was forgotten at once")
	}
	pass(time.Minute)
	all.sweep()
	if all.byKey["closed"] != nil || all.byKey["open"] != open || all.byKey["used"] != used {
		t.Errorf("after a minute: %v", all.byKey)
	}
	pass(17 * time.Minute)
	all.sweep()
	if len(all.byKey) != 1 {
		t.Errorf("after 18 minutes: %v", all.byKey)
	}
}
