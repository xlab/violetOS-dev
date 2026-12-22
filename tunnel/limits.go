package main

import (
	"log/slog"
	"maps"
	"math"
	"sync"
	"time"
)

const (
	kib = 1 << 10
	mib = 1 << 20
	gib = 1 << 30
)

// limits are per client address (an IPv4 address or an IPv6 /64) unless they say otherwise.
type limits struct {
	open     int  // connections at a time; one phone has 32 sockets
	allOpen  int  // of every client together: about what 256 MiB of memory hold
	connects rate // new connections
	// New connections of every client together.
	allConnects rate
	speed       rate // bytes, both ways
	// Bytes, both ways: so much at full speed, then slowly.
	quota  rate
	perDay int64 // bytes of every client together in one UTC day: what this service may cost

	idle    time.Duration // without a byte either way
	life    time.Duration // of one connection
	message int64         // the largest message from the page
	window  int64         // bytes on their way to the page that it has not said it has read
	// Proxies, Cloudflare's among them, cut a WebSocket that is silent for about 100 seconds.
	keepalive time.Duration
}

type rate struct{ size, perSecond float64 }

func defaultLimits() limits {
	return limits{
		open:        40,
		allOpen:     400,
		connects:    rate{120, 2},
		allConnects: rate{300, 50},
		speed:       rate{4 * mib, 4 * mib},
		quota:       rate{1 * gib, 64 * kib},
		perDay:      20 * gib,
		idle:        10 * time.Minute,
		life:        6 * time.Hour,
		message:     64 * kib,
		window:      1 * mib,
		keepalive:   45 * time.Second,
	}
}

// What a new connection takes from `connects`. Guessing passwords and looking for open ports is slow here.
const (
	connectCost = 1
	sshCost     = 12
	failureCost = 3 // more, when it does not connect
)

func cost(port uint16) float64 {
	if port == 22 {
		return sshCost
	}
	return connectCost
}

// bucket holds up to rate.size and fills at rate.perSecond. It can be overdrawn.
type bucket struct {
	rate
	level float64
	at    time.Time
}

func newBucket(r rate, now time.Time) bucket { return bucket{r, r.size, now} }

func (b *bucket) fill(now time.Time) float64 {
	if d := now.Sub(b.at).Seconds(); d > 0 {
		b.level = min(b.size, b.level+d*b.perSecond)
		b.at = now
	}
	return b.level
}

// take returns how long to wait until the bucket is not overdrawn.
func (b *bucket) take(n float64, now time.Time) time.Duration {
	b.level = b.fill(now) - n
	if b.level >= 0 {
		return 0
	}
	return time.Duration(math.Ceil(-b.level / b.perSecond * float64(time.Second)))
}

// clients counts what everybody uses. It lives as long as the container; only the day's bytes are handed to the next.
type clients struct {
	limits limits
	now    func() time.Time

	mu       sync.Mutex
	byKey    map[string]*client
	open     int
	connects bucket
	day      string
	dayBytes int64
	// Since the last summary.
	opened  int
	refused map[string]int
}

type client struct {
	all      *clients
	key      string
	open     int
	connects bucket
	speed    bucket
	quota    bucket
	// What was logged about it since the last summary.
	noted map[string]bool
}

func newClients(l limits, day string, dayBytes int64) *clients {
	return &clients{
		limits:   l,
		now:      time.Now,
		byKey:    map[string]*client{},
		connects: newBucket(l.allConnects, time.Now()),
		day:      day,
		dayBytes: dayBytes,
		refused:  map[string]int{},
	}
}

// enter admits a new connection, which must leave() again. It returns nil when there are too many.
func (all *clients) enter(key string, port uint16) *client {
	all.mu.Lock()
	defer all.mu.Unlock()
	now := all.now()
	c := all.byKey[key]
	if c == nil {
		c = &client{
			all:      all,
			key:      key,
			connects: newBucket(all.limits.connects, now),
			speed:    newBucket(all.limits.speed, now),
			quota:    newBucket(all.limits.quota, now),
			noted:    map[string]bool{},
		}
	}
	switch {
	case c.open >= all.limits.open:
		c.note("open connections")
		return nil
	case c.connects.fill(now) < cost(port):
		c.note("new connections")
		return nil
	case all.open >= all.limits.allOpen:
		all.refused["open connections of all"]++
		return nil
	case all.connects.fill(now) < connectCost:
		all.refused["new connections of all"]++
		return nil
	case all.spent(now) >= all.limits.perDay:
		all.refused["bytes of all in a day"]++
		return nil
	}
	all.byKey[key] = c
	c.connects.take(cost(port), now)
	all.connects.take(connectCost, now)
	c.open++
	all.open++
	all.opened++
	return c
}

func (c *client) leave() {
	c.all.mu.Lock()
	defer c.all.mu.Unlock()
	c.open--
	c.all.open--
}

// failed is told of a connection that did not come about, and why.
func (c *client) failed(why string, port uint16) {
	c.all.mu.Lock()
	defer c.all.mu.Unlock()
	c.connects.take(failureCost, c.all.now())
	if why == "forbidden" {
		c.note("forbidden", "port", port)
	}
}

// moved counts bytes that were carried. The connection then waits so long, or ends when the day's bytes are used up.
func (c *client) moved(n int) (wait time.Duration, ok bool) {
	c.all.mu.Lock()
	defer c.all.mu.Unlock()
	now := c.all.now()
	spent := c.all.spent(now)
	c.all.dayBytes += int64(n)
	return max(c.speed.take(float64(n), now), c.quota.take(float64(n), now)), spent < c.all.limits.perDay
}

func (all *clients) spent(now time.Time) int64 {
	if day := now.UTC().Format(time.DateOnly); day != all.day {
		all.day, all.dayBytes = day, 0
	}
	return all.dayBytes
}

// note counts and logs who ran into a limit, once a minute for each. It never says where to.
func (c *client) note(why string, more ...any) {
	c.all.refused[why]++
	if !c.noted[why] {
		c.noted[why] = true
		slog.Warn("refused", append([]any{"client", c.key, "why", why}, more...)...)
	}
}

type status struct {
	Open  int    `json:"open"`
	Day   string `json:"day"`
	Bytes int64  `json:"bytes"`
}

func (all *clients) status() status {
	all.mu.Lock()
	defer all.mu.Unlock()
	bytes := all.spent(all.now())
	return status{all.open, all.day, bytes}
}

// sweep runs every minute: it logs a summary and forgets the clients with nothing left to remember.
func (all *clients) sweep() {
	all.mu.Lock()
	defer all.mu.Unlock()
	now := all.now()
	if all.opened > 0 || all.open > 0 || len(all.refused) > 0 {
		slog.Info("minute", "clients", len(all.byKey), "open", all.open, "opened", all.opened,
			"refused", maps.Clone(all.refused), "dayMiB", all.spent(now)/mib)
	}
	all.opened = 0
	clear(all.refused)
	for key, c := range all.byKey {
		clear(c.noted)
		if c.open == 0 && c.connects.fill(now) == c.connects.size && c.quota.fill(now) == c.quota.size {
			delete(all.byKey, key)
		}
	}
}
