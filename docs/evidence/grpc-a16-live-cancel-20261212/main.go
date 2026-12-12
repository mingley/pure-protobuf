// Compare grpc-go client logging before headers or after one bidi reply.
package main

import (
	"bufio"
	"context"
	"flag"
	"fmt"
	"net"
	"os"
	"os/exec"
	"slices"
	"sync"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/binarylog"
	logpb "google.golang.org/grpc/binarylog/grpc_binarylog_v1"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	pb "google.golang.org/grpc/interop/grpc_testing"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

var afterReply = flag.Bool("after-reply", false, "keep the bidi sender open and finish after reading one reply")

type sink struct {
	sync.Mutex
	callID   uint64
	terminal chan struct{}
	message  string
	origin   string
	check    []logpb.GrpcLogEntry_EventType
}

func (s *sink) Close() error { return nil }
func (s *sink) Write(e *logpb.GrpcLogEntry) error {
	if e.Logger == logpb.GrpcLogEntry_LOGGER_CLIENT {
		s.Lock()
		if len(s.check) == 0 {
			s.callID = e.CallId
			s.message, s.origin = "", ""
		}
		if s.callID == 0 || e.CallId != s.callID || e.SequenceIdWithinCall != uint64(len(s.check)+1) {
			panic("mixed client calls or unexpected event order")
		}
		if e.Type == logpb.GrpcLogEntry_EVENT_TYPE_SERVER_TRAILER && e.GetTrailer().GetStatusCode() != uint32(codes.Canceled) {
			panic("wrong trailer status")
		}
		if e.Type == logpb.GrpcLogEntry_EVENT_TYPE_CANCEL && e.Payload != nil {
			panic("unexpected cancellation payload")
		}
		if t := e.GetTrailer(); t != nil {
			s.message = t.StatusMessage
			for _, entry := range t.GetMetadata().GetEntry() {
				if entry.Key == "x-origin" {
					s.origin = string(entry.Value)
				}
			}
		}
		s.check = append(s.check, e.Type)
		if e.Type == logpb.GrpcLogEntry_EVENT_TYPE_SERVER_TRAILER || e.Type == logpb.GrpcLogEntry_EVENT_TYPE_CANCEL {
			s.terminal <- struct{}{}
		}
		s.Unlock()
	}
	return nil
}

type service struct {
	pb.UnimplementedTestServiceServer
	arrived   chan struct{}
	release   chan struct{}
	cancelled chan struct{}
}

func (s *service) wait(c context.Context, err error) error {
	if err != nil {
		return err
	}
	close(s.arrived)
	select {
	case <-s.release:
		return status.Error(codes.Canceled, "peer")
	case <-c.Done():
		close(s.cancelled)
		return c.Err()
	}
}

func (s *service) StreamingInputCall(st grpc.ClientStreamingServer[pb.StreamingInputCallRequest, pb.StreamingInputCallResponse]) error {
	_, err := st.Recv()
	return s.wait(st.Context(), err)
}

func (s *service) FullDuplexCall(st grpc.BidiStreamingServer[pb.StreamingOutputCallRequest, pb.StreamingOutputCallResponse]) error {
	_, err := st.Recv()
	if err == nil && *afterReply {
		err = st.Send(&pb.StreamingOutputCallResponse{})
		st.SetTrailer(metadata.Pairs("x-origin", "remote"))
	}
	return s.wait(st.Context(), err)
}

func must(err error) {
	if err != nil {
		panic(err)
	}
}

// With a native client path, run each origin against the same Go service.
func runNative(svc *service, addr string, bidi, local bool) {
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, flag.Arg(0), addr, fmt.Sprint(bidi), fmt.Sprint(local), fmt.Sprint(*afterReply))
	cmd.Stderr = os.Stderr
	stdout, err := cmd.StdoutPipe()
	must(err)
	lines := bufio.NewScanner(stdout)
	pipe, err := cmd.StdinPipe()
	must(err)
	must(cmd.Start())
	select {
	case <-svc.arrived:
		// A successful Send does not prove that the client read the reply.
		if *afterReply && (!lines.Scan() || lines.Text() != "reply") {
			panic("native client did not read the first reply")
		}
		if local {
			_, err = fmt.Fprintln(pipe, "received")
			must(err)
		} else {
			close(svc.release)
		}
	case <-ctx.Done():
		panic("Go server missed the native payload")
	}
	if local {
		select {
		case <-svc.cancelled:
			_, err = fmt.Fprintln(pipe, "cancelled")
			must(err)
		case <-ctx.Done():
			panic("Go handler missed cancellation")
		}
	}
	for lines.Scan() {
		fmt.Println(lines.Text())
	}
	must(lines.Err())
	must(cmd.Wait())
}

func run(logger *sink, bidi, local, gated bool) {
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	must(err)
	srv := grpc.NewServer()
	defer srv.Stop()
	svc := &service{arrived: make(chan struct{}), release: make(chan struct{}), cancelled: make(chan struct{})}
	pb.RegisterTestServiceServer(srv, svc)
	go srv.Serve(lis)
	if flag.NArg() == 1 {
		runNative(svc, lis.Addr().String(), bidi, local)
		return
	}
	conn, err := grpc.NewClient("passthrough:///"+lis.Addr().String(), grpc.WithTransportCredentials(insecure.NewCredentials()))
	must(err)
	defer conn.Close()
	client := pb.NewTestServiceClient(conn)
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	var stream grpc.ClientStream
	var answer any
	if bidi {
		st, err := client.FullDuplexCall(ctx)
		must(err)
		must(st.Send(&pb.StreamingOutputCallRequest{}))
		stream = st
		answer = &pb.StreamingOutputCallResponse{}
	} else {
		st, err := client.StreamingInputCall(ctx)
		must(err)
		must(st.Send(&pb.StreamingInputCallRequest{}))
		stream = st
		answer = &pb.StreamingInputCallResponse{}
	}
	select {
	case <-svc.arrived:
	case <-ctx.Done():
		panic("server missed payload")
	}
	if *afterReply {
		must(stream.RecvMsg(answer))
	}
	if local {
		cancel()
		if gated {
			select {
			case <-logger.terminal:
			case <-time.After(time.Second * 2):
				panic("no event before read")
			}
		}
	} else {
		close(svc.release)
	}
	err = stream.RecvMsg(answer)
	if status.Code(err) != codes.Canceled {
		panic(fmt.Sprint(err))
	}
	if !local && status.Convert(err).Message() != "peer" {
		panic("wrong origin")
	}
	if !local && *afterReply && !slices.Equal(stream.Trailer().Get("x-origin"), []string{"remote"}) {
		panic("missing peer trailer")
	}
	if local {
		select {
		case <-svc.cancelled:
		case <-time.After(2 * time.Second):
			panic("handler missed local cancellation")
		}
	}
	cancel()
	if !gated {
		select {
		case <-logger.terminal:
		case <-time.After(time.Second * 2):
			panic("no event after read")
		}
	}
	logger.Lock()
	defer logger.Unlock()
	events := logger.check
	prefix := []logpb.GrpcLogEntry_EventType{
		logpb.GrpcLogEntry_EVENT_TYPE_CLIENT_HEADER, logpb.GrpcLogEntry_EVENT_TYPE_CLIENT_MESSAGE,
	}
	if *afterReply {
		prefix = append(prefix, logpb.GrpcLogEntry_EVENT_TYPE_SERVER_HEADER, logpb.GrpcLogEntry_EVENT_TYPE_SERVER_MESSAGE)
	}
	if len(events) != len(prefix)+1 || !slices.Equal(events[:len(prefix)], prefix) {
		panic(fmt.Sprint("unexpected client events: ", events))
	}
	// An immediate RecvMsg races the context watcher. Allow either terminal event.
	last := events[len(prefix)]
	cancelEvent := last == logpb.GrpcLogEntry_EVENT_TYPE_CANCEL
	trailerEvent := last == logpb.GrpcLogEntry_EVENT_TYPE_SERVER_TRAILER
	if (!cancelEvent && !trailerEvent) || (gated && !cancelEvent) ||
		(!local && (!trailerEvent || logger.message != "peer" || (*afterReply && logger.origin != "remote"))) {
		panic(fmt.Sprint("wrong terminal event: ", events))
	}
	fmt.Printf("bidi=%t after=%t local=%t gated=%t code=%s client-events=%v\n", bidi, *afterReply, local, gated, status.Code(err), events)
	logger.check = nil
}

func main() {
	flag.Parse()
	if flag.NArg() > 1 {
		panic("usage: probe [-after-reply] [path-to-native-client]")
	}
	logger := &sink{terminal: make(chan struct{}, 8)}
	binarylog.SetSink(logger)
	for _, bidi := range []bool{false, true} {
		if *afterReply && !bidi {
			continue
		}
		for _, local := range []bool{false, true} {
			run(logger, bidi, local, false)
			if local && flag.NArg() == 0 {
				run(logger, bidi, local, true)
			}
		}
	}
}
