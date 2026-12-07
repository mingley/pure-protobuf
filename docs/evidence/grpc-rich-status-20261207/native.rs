use pbrs_grpc::hello::{GreeterClient, HelloRequest};
use pbrs_grpc::{Code, Request};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let endpoint = std::env::args()
        .nth(1)
        .unwrap()
        .parse::<std::net::SocketAddr>()
        .unwrap();
    let client = GreeterClient::connect(endpoint).await.unwrap();
    for case in std::env::args().skip(2) {
        let mut request = Request::new(HelloRequest::new());
        request.metadata_mut().insert("x-fixture", &case).unwrap();
        let status = match client.say_hello(request).await {
            Err(status) => status,
            Ok(_) => panic!("expected a terminal error"),
        };
        assert_eq!(status.code(), Code::PermissionDenied);
        assert_eq!(status.message(), "outer");
        let mut raw = String::new();
        for b in status.details() {
            use std::fmt::Write;
            write!(raw, "{b:02x}").unwrap();
        }
        let typed = match status.rpc() {
            Ok(proto) => format!(
                "ok,{},{},{}",
                proto.code(),
                proto.message().to_str().unwrap(),
                proto.details().len()
            ),
            Err(error) => format!("error,{}", error.code().to_i32()),
        };
        println!(
            "{case}\t{}\t{}\t{raw}\t{typed}",
            status.code().to_i32(),
            status.message()
        );
    }
}
