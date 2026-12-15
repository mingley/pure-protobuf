// Send the same schedule and absolute deadlines as the native and Python clients.
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func send(cc *grpc.ClientConn, id int, deadline time.Time) int64 {
	ctx, cancel := context.WithDeadline(context.Background(), deadline)
	defer cancel()
	reply := new(wrapperspb.StringValue)
	err := cc.Invoke(ctx, "/oracle.End/Probe", wrapperspb.String(fmt.Sprintf("%02d", id)), reply)
	if err == nil {
		if reply.Value != "ok" {
			panic("wrong reply")
		}
		return 0
	}
	for errors.Unwrap(err) != nil {
		err = errors.Unwrap(err)
	}
	s := status.Convert(err)
	if !(s.Code() == codes.Unavailable && s.Message() == "outage") && s.Code() != codes.DeadlineExceeded && s.Code() != codes.ResourceExhausted {
		panic(err)
	}
	return int64(s.Code())
}

func main() {
	n, err := strconv.Atoi(os.Args[3])
	if err != nil {
		panic(err)
	}
	channels := make([]*grpc.ClientConn, n)
	for i := range channels {
		cc, err := grpc.NewClient("passthrough:///"+os.Args[1], grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithDefaultServiceConfig(os.Args[2]), grpc.WithDefaultCallOptions(grpc.MaxCallSendMsgSize(4)))
		if err != nil {
			panic(err)
		}
		defer cc.Close()
		channels[i] = cc
	}
	for _, id := range []int{98, 99} {
		if send(channels[id%n], id, time.Now().Add(3*time.Second)) != 0 {
			panic("warmup failed")
		}
	}
	items := strings.Split(os.Args[4], ";")
	plan := make([][4]int64, len(items))
	for i, item := range items {
		p := &plan[i]
		if _, err := fmt.Sscanf(item, "%d,%d,%d,%d", &p[0], &p[1], &p[2], &p[3]); err != nil {
			panic(err)
		}
	}
	rows := make([][4]int64, len(plan))
	var calls sync.WaitGroup
	start := time.Now()
	now := func() int64 { return time.Since(start).Microseconds() }
	for id, p := range plan {
		target := start.Add(time.Duration(p[0]) * time.Microsecond)
		time.Sleep(time.Until(target))
		queued := now()
		calls.Go(func() {
			if p[2] > 0 {
				time.Sleep(time.Duration(p[2]) * time.Microsecond)
			}
			deadline := target.Add(time.Duration(p[1]) * time.Microsecond)
			dispatch := now()
			if !time.Now().Before(deadline) {
				rows[id] = [4]int64{queued, -1, now(), -1}
				return
			}
			code := send(channels[id%n], int(p[3]), deadline)
			rows[id] = [4]int64{queued, dispatch, now(), code}
		})
	}
	calls.Wait()
	if err := json.NewEncoder(os.Stdout).Encode(rows); err != nil {
		panic(err)
	}
}
