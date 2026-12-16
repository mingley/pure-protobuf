// An extra CLI mode on a scratch copy of the CL-09b client.
fn inspect_call() {
    use pbrs::Serialize;
    use pbrs_grpc::{GreeterClient, HelloReply};
    use std::{hint::black_box, mem::size_of_val, time::Duration};

    let ch = Channel::connect_lazy(SocketAddr::from(([127, 0, 0, 1], 1))).unwrap();
    let client = GreeterClient::new(ch.clone());
    for width in [0, 52] {
        let mut msg = HelloRequest::new();
        if width != 0 {
            let name = "x".repeat(width);
            msg.set_name(name.as_str());
        }
        let wire = msg.serialize().unwrap().len();
        assert_eq!(wire, if width == 0 { 0 } else { 54 });
        for cap in [0, 5] {
            let mut first = None;
            for round in 0..65 {
                for generated in [true, false] {
                    let mut req = Request::new(msg.clone());
                    if cap != 0 {
                        req.set_timeout(Duration::from_secs(cap));
                    }
                    count::start();
                    let call = black_box(if generated {
                        client.say_hello(req)
                    } else {
                        ch.unary::<HelloRequest, HelloReply>("/helloworld.Greeter/SayHello", req)
                    });
                    let (n, bytes) = count::stop();
                    let measured = (size_of_val(&call), n, bytes);
                    drop(call);
                    // Let both paths initialize thread-local state before counting.
                    if round > 0 {
                        assert_eq!(*first.get_or_insert(measured), measured);
                    }
                }
            }
            let (handle, allocs, bytes) = first.unwrap();
            println!("{wire} {cap} {handle} {allocs} {bytes}");
        }
    }
}
