// Replay DNS answers against the public gRPC-Go resolver and a real client.
package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"log"
	"net"
	"os"
	"strings"
	"sync/atomic"
	"time"

	"golang.org/x/net/dns/dnsmessage"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/health"
	pb "google.golang.org/grpc/health/grpc_health_v1"
	"google.golang.org/grpc/peer"
	"google.golang.org/grpc/resolver"
	"google.golang.org/grpc/resolver/dns"
	"google.golang.org/grpc/serviceconfig"
	"google.golang.org/grpc/status"
)

type observation struct {
	Selection string `json:"selection,omitempty"`
	Resolver  string `json:"resolver,omitempty"`
	Marker    string `json:"method_marker,omitempty"`
	RPC       string `json:"rpc,omitempty"`
	Backends  int    `json:"backends,omitempty"`
}

func (want observation) matches(got observation) bool {
	if want.Selection != "" {
		return want.Selection == got.Selection && want.Backends == got.Backends
	}
	return want.Resolver == got.Resolver && want.Marker == got.Marker && want.RPC == got.RPC
}

type input struct {
	Name    string          `json:"name"`
	Default json.RawMessage `json:"default_config"`
	Steps   []struct {
		TXT  [][]string  `json:"txt"`
		Want observation `json:"want"`
	} `json:"steps"`
}

type result struct {
	observation
	Raw       *string        `json:"selected_json,omitempty"`
	Addresses int            `json:"addresses"`
	Calls     map[string]int `json:"rpc_backend_counts,omitempty"`
}

// Forward the resolver and ClientConn calls unchanged, recording what the real
// gRPC channel parsed and applied before allowing the next DNS update.
type monitor struct {
	resolver.Builder
	built   chan resolver.Resolver
	updates chan result
}

type observedConn struct {
	resolver.ClientConn
	selected *string
	updates  chan result
}

func (m *monitor) Build(target resolver.Target, cc resolver.ClientConn, opts resolver.BuildOptions) (resolver.Resolver, error) {
	r, err := m.Builder.Build(target, &observedConn{ClientConn: cc, updates: m.updates}, opts)
	if err == nil {
		m.built <- r
	}
	return r, err
}

func (c *observedConn) ParseServiceConfig(raw string) *serviceconfig.ParseResult {
	c.selected = &raw
	return c.ClientConn.ParseServiceConfig(raw)
}

func selection(raw *string) string {
	if raw == nil {
		return "no attribute"
	}
	if *raw == "" {
		return "empty selection"
	}
	var config struct {
		Policies []map[string]json.RawMessage `json:"loadBalancingConfig"`
		Legacy   string                       `json:"loadBalancingPolicy"`
	}
	if json.Unmarshal([]byte(*raw), &config) == nil {
		if len(config.Policies) == 1 && len(config.Policies[0]) == 1 {
			for policy := range config.Policies[0] {
				return policy
			}
		}
		if config.Legacy != "" {
			return "legacy " + config.Legacy
		}
	}
	return *raw
}

func (c *observedConn) UpdateState(state resolver.State) error {
	row := result{Raw: c.selected, Addresses: len(state.Addresses)}
	row.Selection = selection(c.selected)
	c.selected = nil
	switch {
	case state.ServiceConfig == nil:
		row.Resolver = "absent"
	case state.ServiceConfig.Err != nil:
		row.Resolver = "error"
	default:
		row.Resolver = "valid"
	}
	err := c.ClientConn.UpdateState(state)
	c.updates <- row
	return err
}

// The outer slice holds separate TXT records. Each inner slice holds the
// individual DNS character strings of one record.
func serveDNS(conn net.PacketConn, records *atomic.Value) {
	var buf [4096]byte
	for {
		n, addr, err := conn.ReadFrom(buf[:])
		if err != nil {
			return
		}
		var query dnsmessage.Message
		if err := query.Unpack(buf[:n]); err != nil {
			log.Fatal(err)
		}
		answer := dnsmessage.Message{
			Header:    dnsmessage.Header{ID: query.ID, Response: true, Authoritative: true, RecursionDesired: query.RecursionDesired, RecursionAvailable: true},
			Questions: query.Questions,
		}
		for _, q := range query.Questions {
			hdr := dnsmessage.ResourceHeader{Name: q.Name, Class: dnsmessage.ClassINET, TTL: 1}
			switch {
			case q.Name.String() == "a2.test." && q.Type == dnsmessage.TypeA:
				for _, ip := range []byte{1, 2} {
					answer.Answers = append(answer.Answers, dnsmessage.Resource{Header: hdr, Body: &dnsmessage.AResource{A: [4]byte{127, 0, 0, ip}}})
				}
			case q.Name.String() == "_grpc_config.a2.test." && q.Type == dnsmessage.TypeTXT:
				for _, rr := range records.Load().([][]string) {
					answer.Answers = append(answer.Answers, dnsmessage.Resource{Header: hdr, Body: &dnsmessage.TXTResource{TXT: rr}})
				}
			}
		}
		wire, err := answer.Pack()
		if err != nil {
			log.Fatal(err)
		}
		if _, err = conn.WriteTo(wire, addr); err != nil {
			return
		}
	}
}

func healthServers() (int, func(), error) {
	first, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return 0, nil, err
	}
	port := first.Addr().(*net.TCPAddr).Port
	second, err := net.Listen("tcp4", fmt.Sprintf("127.0.0.2:%d", port))
	if err != nil {
		first.Close()
		return 0, nil, err
	}
	servers := []*grpc.Server{}
	for _, listener := range []net.Listener{first, second} {
		server := grpc.NewServer()
		pb.RegisterHealthServer(server, health.NewServer())
		go server.Serve(listener)
		servers = append(servers, server)
	}
	return port, func() {
		for _, server := range servers {
			server.Stop()
		}
	}, nil
}

func checkRPC(client pb.HealthClient, wait bool) (string, codes.Code, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	var remote peer.Peer
	reply, err := client.Check(ctx, &pb.HealthCheckRequest{}, grpc.WaitForReady(wait), grpc.Peer(&remote))
	if err != nil {
		return "", status.Code(err), nil
	}
	if reply.Status != pb.HealthCheckResponse_SERVING {
		return "", codes.OK, fmt.Errorf("health response %v", reply.Status)
	}
	ip, _, err := net.SplitHostPort(remote.Addr.String())
	return ip, codes.OK, err
}

func run(in input, port int) ([]result, error) {
	if len(in.Steps) == 0 {
		return nil, fmt.Errorf("no DNS steps")
	}
	conn, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	var records atomic.Value
	records.Store(in.Steps[0].TXT)
	go serveDNS(conn, &records)
	m := &monitor{resolver.Get("dns"), make(chan resolver.Resolver, 1), make(chan result, 8)}
	opts := []grpc.DialOption{grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithNoProxy(), grpc.WithResolvers(m)}
	if in.Default != nil {
		opts = append(opts, grpc.WithDefaultServiceConfig(string(in.Default)))
	}
	channel, err := grpc.NewClient(fmt.Sprintf("dns://%s/a2.test.:%d", conn.LocalAddr(), port), opts...)
	if err != nil {
		return nil, err
	}
	defer channel.Close()
	channel.Connect()
	var r resolver.Resolver
	select {
	case r = <-m.built:
	case <-time.After(4 * time.Second):
		return nil, fmt.Errorf("DNS resolver did not start")
	}
	client := pb.NewHealthClient(channel)
	var out []result
	for i, step := range in.Steps {
		if i > 0 {
			records.Store(step.TXT)
			r.ResolveNow(resolver.ResolveNowOptions{})
		}
		var row result
		select {
		case row = <-m.updates:
		case <-time.After(5 * time.Second):
			return nil, fmt.Errorf("DNS update %d timed out", i)
		}
		row.Marker = "unset"
		if w := channel.GetMethodConfig(pb.Health_Check_FullMethodName).WaitForReady; w != nil {
			if *w {
				row.Marker = "dns"
			} else {
				row.Marker = "default"
			}
		}
		want := step.Want
		if want.RPC != "" {
			_, code, err := checkRPC(client, want.RPC == "OK")
			if err != nil {
				return nil, err
			}
			row.RPC = code.String()
		}
		if want.Backends != 0 {
			row.Calls = make(map[string]int)
			for range 32 {
				ip, code, err := checkRPC(client, true)
				if err != nil {
					return nil, err
				}
				if code != codes.OK {
					return nil, fmt.Errorf("health call returned %s", code)
				}
				row.Calls[ip]++
				time.Sleep(2 * time.Millisecond)
			}
			row.Backends = len(row.Calls)
		}
		if row.Addresses != 2 || !want.matches(row.observation) {
			return nil, fmt.Errorf("step %d wanted %+v, got %+v", i, want, row)
		}
		out = append(out, row)
	}
	return out, nil
}

func main() {
	dns.SetMinResolutionInterval(time.Millisecond)
	port, stop, err := healthServers()
	if err != nil {
		log.Fatal(err)
	}
	defer stop()
	host, err := os.Hostname()
	if err != nil {
		log.Fatal(err)
	}
	hostJSON, err := json.Marshal(host)
	if err != nil {
		log.Fatal(err)
	}
	scan := bufio.NewScanner(os.Stdin)
	for scan.Scan() {
		var in input
		if err := json.Unmarshal(scan.Bytes(), &in); err != nil {
			log.Fatal(err)
		}
		for _, step := range in.Steps {
			for _, record := range step.TXT {
				for i, wire := range record {
					record[i] = strings.ReplaceAll(wire, `"@HOST@"`, string(hostJSON))
				}
			}
		}
		steps, err := run(in, port)
		if err != nil {
			log.Fatalf("%s: %v", in.Name, err)
		}
		if err := json.NewEncoder(os.Stdout).Encode(map[string]any{"name": in.Name, "steps": steps}); err != nil {
			log.Fatal(err)
		}
	}
	if err := scan.Err(); err != nil {
		log.Fatal(err)
	}
}
