// Command keepalive checks A8 PING limits in both directions against grpc-go.
// Run from tests/interop/go. It takes about a minute, because grpc-go never
// sends keepalive PINGs more often than every ten seconds.
package main

import (
	"bytes"
	"context"
	"fmt"
	"log"
	"net"
	"os"
	"os/exec"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	pb "google.golang.org/grpc/interop/grpc_testing"
	"google.golang.org/grpc/keepalive"
)

const root = "../../.."

// tap keeps what a connection received.
type tap struct {
	net.Conn
	mu   sync.Mutex
	seen []byte
}

func (t *tap) Read(p []byte) (int, error) {
	n, err := t.Conn.Read(p)
	t.mu.Lock()
	defer t.mu.Unlock()
	t.seen = append(t.seen, p[:n]...)
	return n, err
}

func (t *tap) refused() bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	// ENHANCE_YOUR_CALM is 11.
	return bytes.Contains(t.seen, []byte("\x00\x00\x00\x0btoo_many_pings"))
}

// goClient lets grpc-go send PINGs that the native server does not permit.
func goClient() error {
	build := exec.Command("cargo", "build", "--locked", "-p", "pbrs-grpc", "--bin", "pbrs-grpc-interop-server")
	build.Dir = root
	if output, err := build.CombinedOutput(); err != nil {
		return fmt.Errorf("cargo build: %w\n%s", err, output)
	}
	probe, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return err
	}
	address := probe.Addr().String()
	port := probe.Addr().(*net.TCPAddr).Port
	probe.Close()
	server := exec.Command("cargo", "run", "--locked", "-p", "pbrs-grpc", "--bin", "pbrs-grpc-interop-server",
		"--", fmt.Sprintf("--port=%d", port), "--use_tls=false")
	server.Dir = root
	server.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := server.Start(); err != nil {
		return err
	}
	defer server.Wait()
	defer syscall.Kill(-server.Process.Pid, syscall.SIGKILL)

	var mu sync.Mutex
	var taps []*tap
	dial := func(ctx context.Context, address string) (net.Conn, error) {
		conn, err := new(net.Dialer).DialContext(ctx, "tcp", address)
		if err != nil {
			return nil, err
		}
		mu.Lock()
		defer mu.Unlock()
		taps = append(taps, &tap{Conn: conn})
		return taps[len(taps)-1], nil
	}
	conn, err := grpc.NewClient("passthrough:///"+address, grpc.WithContextDialer(dial),
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithKeepaliveParams(keepalive.ClientParameters{Time: 10 * time.Second, PermitWithoutStream: true}))
	if err != nil {
		return err
	}
	defer conn.Close()
	client := pb.NewTestServiceClient(conn)
	call := func() error {
		ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		_, err := client.EmptyCall(ctx, &pb.Empty{}, grpc.WaitForReady(true))
		return err
	}
	if err := call(); err != nil {
		return err
	}
	mu.Lock()
	first := taps[0]
	mu.Unlock()
	start := time.Now()
	for !first.refused() {
		if time.Since(start) > 60*time.Second {
			return fmt.Errorf("no GOAWAY after %s", time.Since(start))
		}
		time.Sleep(100 * time.Millisecond)
	}
	if early := time.Since(start); early < 25*time.Second {
		return fmt.Errorf("GOAWAY after only %s", early)
	}
	return call()
}

type peer struct {
	pb.UnimplementedTestServiceServer
}

func (peer) EmptyCall(context.Context, *pb.Empty) (*pb.Empty, error) {
	return &pb.Empty{}, nil
}

type counter struct {
	net.Listener
	accepted atomic.Int32
}

func (c *counter) Accept() (net.Conn, error) {
	conn, err := c.Listener.Accept()
	if err == nil {
		c.accepted.Add(1)
	}
	return conn, err
}

// nativeClient sends PINGs too often to grpc-go, which refuses twice.
func nativeClient() error {
	inner, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return err
	}
	listener := &counter{Listener: inner}
	server := grpc.NewServer(grpc.KeepaliveEnforcementPolicy(
		keepalive.EnforcementPolicy{MinTime: time.Second, PermitWithoutStream: true}))
	defer server.Stop()
	pb.RegisterTestServiceServer(server, peer{})
	go server.Serve(listener)

	cmd := exec.Command("cargo", "test", "--locked", "-p", "pbrs-grpc", "--test", "go_keepalive", "--", "--ignored", "--nocapture")
	cmd.Dir = root
	cmd.Env = append(os.Environ(), "PBRS_GO_KEEPALIVE_ADDR="+inner.Addr().String())
	output, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("cargo test: %w\n%s", err, output)
	}
	if !bytes.Contains(output, []byte("A8 native client assertions passed")) {
		return fmt.Errorf("native assertions did not run\n%s", output)
	}
	// 0.4 and 0.8 seconds are too often. 1.6 seconds is not.
	if n := listener.accepted.Load(); n != 3 {
		return fmt.Errorf("%d connections, want 3", n)
	}
	return nil
}

func main() {
	log.SetFlags(0)
	for _, check := range []struct {
		name string
		run  func() error
	}{
		{"grpc-go client, pbrs-grpc server", goClient},
		{"pbrs-grpc client, grpc-go server", nativeClient},
	} {
		if err := check.run(); err != nil {
			log.Fatalf("%s: %v", check.name, err)
		}
		fmt.Printf("%s passed\n", check.name)
	}
}
