// The TCP side of the phone's network (docs/network.md): each WebSocket becomes one TCP connection.
package main

import (
	"context"
	"errors"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
	"time"
)

func main() {
	slog.SetDefault(slog.New(slog.NewJSONHandler(os.Stdout, nil)))
	if err := run(); err != nil {
		slog.Error("stopped", "error", err.Error())
		os.Exit(1)
	}
}

func run() error {
	limits := defaultLimits()
	if v := os.Getenv("DAY_GIB"); v != "" {
		day, err := strconv.ParseInt(v, 10, 32)
		if err != nil {
			return err
		}
		limits.perDay = day * gib
	}
	// What the container before this one carried today.
	carried, _ := strconv.ParseInt(os.Getenv("DAY_BYTES"), 10, 64)
	s := &server{
		guard:   newGuard(os.Getenv("OWN_NAME")),
		clients: newClients(limits, os.Getenv("DAY"), carried),
	}
	if v := os.Getenv("DEV_ORIGINS"); v != "" {
		s.devOrigins = strings.Split(v, ",")
	}

	stop, cancel := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer cancel()
	web := &http.Server{
		Addr:              envOr("LISTEN", ":8080"),
		Handler:           s.handler(),
		ReadHeaderTimeout: 10 * time.Second,
		MaxHeaderBytes:    16 * kib,
		BaseContext:       func(net.Listener) context.Context { return stop },
		ConnContext:       limitPage,
	}
	go func() {
		for range time.Tick(time.Minute) {
			s.clients.sweep()
		}
	}()
	go func() {
		<-stop.Done()
		// A TCP connection cannot move to another container, so there is no use in waiting: the tunnels say goodbye
		// and the phone's programs connect again, to the next one.
		_ = web.Close()
	}()
	slog.Info("listening", "address", web.Addr, "day", s.clients.status().Day, "dayMiB", carried/mib)
	if err := web.ListenAndServe(); !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	done := make(chan struct{})
	go func() {
		s.tunnels.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(6 * time.Second):
	}
	return nil
}

func envOr(name, fallback string) string {
	if v := os.Getenv(name); v != "" {
		return v
	}
	return fallback
}
