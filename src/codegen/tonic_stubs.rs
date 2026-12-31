//! Client and server stubs for Tonic's transport.
//!
//! The default output puts a service's trait, client and server next to its
//! messages. [`Config::tonic_prost_layout`] puts them where tonic-build does.

use super::*;
use crate::dynamic::{MethodDescriptor, ServiceDescriptor};

/// Resolve the built-in codec before inserting any configured user path.
fn service_codec_path() -> std::borrow::Cow<'static, str> {
    if CODEC_PATH.with(|configured| configured.borrow().is_some()) {
        std::borrow::Cow::Owned(tonic_codec_path())
    } else {
        adapter_codec_path()
    }
}

const BOX_FUTURE: &str = "::core::pin::Pin<::std::boxed::Box<dyn ::core::future::Future<Output = ::core::result::Result<";

/// A service with the names of its generated items.
struct Names<'a> {
    svc: &'a ServiceDescriptor,
    service: String,
    /// Use the module layout of tonic-build.
    modules: bool,
}

impl Names<'_> {
    fn client(&self) -> String {
        format!("{}Client", self.service)
    }

    fn server(&self) -> String {
        format!("{}Server", self.service)
    }

    fn method(&self, m: &MethodDescriptor) -> String {
        if self.modules {
            prost_snake(&m.name)
        } else {
            to_snake(&m.name)
        }
    }

    fn path(&self, m: &MethodDescriptor) -> String {
        format!("/{}/{}", self.svc.full_name, m.name)
    }

    /// Path of a message from the module that holds the stubs.
    fn message(&self, full_name: &str) -> String {
        let path = rust_type_path(full_name);
        if self.modules && !is_extern_type(full_name) {
            format!("super::{path}")
        } else {
            path
        }
    }

    /// Whether handlers and callers see this message as `()`, as in prost.
    fn is_unit(&self, full_name: &str, streaming: bool) -> bool {
        self.modules
            && !streaming
            && full_name.trim_start_matches('.') == "google.protobuf.Empty"
            && match_extern_type(full_name)
                .is_some_and(|path| path == format!("{}::wkt::Empty", runtime_crate_path()))
    }

    /// Handlers return `BoxStream` in place of an associated type.
    fn boxed_streams(&self) -> bool {
        self.modules && generate_default_stubs()
    }

    fn response_stream(&self, m: &MethodDescriptor, owner: &str) -> String {
        if self.boxed_streams() {
            format!(
                "::tonic::codegen::BoxStream<{}>",
                self.message(&m.output_type)
            )
        } else {
            format!("{owner}::{}Stream", m.name)
        }
    }
}

pub(crate) fn emit_service(src: &mut String, svc: &ServiceDescriptor) {
    let mut svc_clone = (*svc).clone();
    svc_clone.methods.sort_by(|a, b| a.name.cmp(&b.name));
    let svc = &svc_clone;
    if tonic_prost_layout() {
        let (package, name) = svc
            .full_name
            .rsplit_once('.')
            .unwrap_or(("", &svc.full_name));
        let names = Names {
            svc,
            service: prost_camel(name),
            modules: true,
        };
        if build_client() {
            let _ = writeln!(src, "/// Generated client implementations.");
            emit_client_mod_attributes(src, package, &svc.full_name);
            let _ = writeln!(src, "pub mod {}_client {{", module_stem(name));
            emit_client(src, &names);
            let _ = writeln!(src, "}}");
        }
        if build_server() {
            let _ = writeln!(src, "/// Generated server implementations.");
            emit_server_mod_attributes(src, package, &svc.full_name);
            let _ = writeln!(src, "pub mod {}_server {{", module_stem(name));
            emit_trait(src, &names);
            emit_server(src, &names);
            let _ = writeln!(src, "}}");
        }
        return;
    }
    let names = Names {
        svc,
        service: rust_ident(&svc.full_name),
        modules: false,
    };
    if build_server() {
        emit_trait(src, &names);
    }
    if build_client() {
        emit_client(src, &names);
    }
    if build_server() {
        emit_server(src, &names);
    }
}

/// Start of a service's module names in tonic-build, which splits before every
/// capital: `XDSService` gives `x_d_s_service`.
fn module_stem(name: &str) -> String {
    let camel = prost_camel(name);
    let mut out = String::new();
    let mut chars = camel.trim_start_matches("r#").chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c.to_ascii_lowercase());
        if chars.peek().is_some_and(|next| next.is_uppercase()) {
            out.push('_');
        }
    }
    out
}

fn emit_service_docs(src: &mut String, svc: &ServiceDescriptor) {
    emit_doc_comments(src, &svc.comments, "", &svc.full_name, None);
    if !svc.comments.is_empty() {
        let _ = writeln!(src, "///");
    }
    let _ = writeln!(src, "/// The `{}` service.", svc.full_name);
}

fn emit_method_docs(src: &mut String, names: &Names<'_>, m: &MethodDescriptor) {
    let req = rust_type_path(&m.input_type);
    let resp = rust_type_path(&m.output_type);
    emit_doc_comments(
        src,
        &m.comments,
        "    ",
        &names.svc.full_name,
        Some(&m.name),
    );
    if !m.comments.is_empty() {
        let _ = writeln!(src, "    ///");
    }
    let shape = shape_of(m, &"::pbrs_grpc");
    let _ = writeln!(src, "    /// {} call: `{}`.", shape.description, m.name);
    let _ = match (m.client_streaming, m.server_streaming) {
        (false, false) => writeln!(
            src,
            "    /// Streaming signature: Unary `{req}` -> `{resp}`."
        ),
        (true, false) => writeln!(
            src,
            "    /// Streaming signature: Client-streaming stream of `{req}` -> `{resp}`."
        ),
        (false, true) => writeln!(
            src,
            "    /// Streaming signature: Server-streaming `{req}` -> stream of `{resp}`."
        ),
        (true, true) => writeln!(
            src,
            "    /// Streaming signature: Bidirectional-streaming stream of `{req}` -> stream of `{resp}`."
        ),
    };
    if m.deprecated {
        let _ = writeln!(src, "    ///");
        let _ = writeln!(src, "    /// # Deprecated");
        let _ = writeln!(src, "    #[deprecated]");
    }
}

fn emit_trait(src: &mut String, names: &Names<'_>) {
    let svc = names.svc;
    emit_service_docs(src, svc);
    if svc.deprecated {
        let _ = writeln!(src, "///");
        let _ = writeln!(src, "/// # Deprecated");
        let _ = writeln!(src, "#[deprecated]");
    }
    let bare = svc.full_name.rsplit('.').next().unwrap_or(&svc.full_name);
    emit_trait_attributes(src, bare, &svc.full_name);
    if names.modules {
        let _ = writeln!(src, "#[::tonic::async_trait]");
    }
    let _ = writeln!(
        src,
        "pub trait {}: ::core::marker::Send + ::core::marker::Sync + 'static {{",
        names.service
    );
    for m in &svc.methods {
        emit_service_trait_method(src, names, m);
    }
    let _ = writeln!(src, "}}");
}

fn emit_service_trait_method(src: &mut String, names: &Names<'_>, m: &MethodDescriptor) {
    let fn_name = names.method(m);
    let resp = names.message(&m.output_type);
    emit_method_docs(src, names, m);
    if m.server_streaming && !names.boxed_streams() {
        let _ = writeln!(
            src,
            "    type {}Stream: ::tonic::codegen::tokio_stream::Stream<Item = ::core::result::Result<{resp}, ::tonic::Status>> + ::core::marker::Send + 'static;",
            m.name
        );
    }
    let request = if m.client_streaming {
        format!("::tonic::Streaming<{}>", names.message(&m.input_type))
    } else if names.is_unit(&m.input_type, false) {
        "()".to_string()
    } else {
        names.message(&m.input_type)
    };
    let response = if m.server_streaming {
        names.response_stream(m, "Self")
    } else if names.is_unit(&m.output_type, false) {
        "()".to_string()
    } else {
        resp
    };
    let result = format!("::core::result::Result<::tonic::Response<{response}>, ::tonic::Status>");
    if !names.modules {
        let _ = writeln!(
            src,
            "    fn {fn_name}(&self, request: ::tonic::Request<{request}>) -> impl ::core::future::Future<Output = {result}> + ::core::marker::Send;"
        );
        return;
    }
    let receiver = if use_arc_self() {
        "self: ::std::sync::Arc<Self>"
    } else {
        "&self"
    };
    let body = if generate_default_stubs() {
        " { ::core::result::Result::Err(::tonic::Status::unimplemented(\"Not yet implemented\")) }"
    } else {
        ";"
    };
    let _ = writeln!(
        src,
        "    async fn {fn_name}({receiver}, request: ::tonic::Request<{request}>) -> {result}{body}"
    );
}

fn emit_client(src: &mut String, names: &Names<'_>) {
    let client = names.client();
    if names.modules {
        emit_service_docs(src, names.svc);
    }
    emit_client_attributes(src, &names.svc.full_name, "");
    let _ = writeln!(src, "#[derive(::core::clone::Clone, ::core::fmt::Debug)]");
    let _ = writeln!(src, "pub struct {client}<T> {{");
    let _ = writeln!(src, "    inner: ::tonic::client::Grpc<T>,");
    let _ = writeln!(src, "}}");
    // An RPC can claim one of these names. Its method then takes the place of
    // the constructor.
    let free = |name: &str| names.svc.methods.iter().all(|m| names.method(m) != name);
    if build_transport() && free("connect") {
        let _ = writeln!(src, "impl {client}<::tonic::transport::Channel> {{");
        let _ = writeln!(
            src,
            "    /// Connect to `dst`, such as `\"http://[::1]:50051\"`."
        );
        let _ = writeln!(
            src,
            "    pub async fn connect<D>(dst: D) -> ::core::result::Result<Self, ::tonic::transport::Error>"
        );
        let _ = writeln!(src, "    where");
        let _ = writeln!(
            src,
            "        D: ::core::convert::TryInto<::tonic::transport::Endpoint>,"
        );
        let _ = writeln!(
            src,
            "        D::Error: ::core::convert::Into<::tonic::codegen::StdError>,"
        );
        let _ = writeln!(src, "    {{");
        let _ = writeln!(
            src,
            "        ::core::result::Result::Ok(Self::new(::tonic::transport::Endpoint::new(dst)?.connect().await?))"
        );
        let _ = writeln!(src, "    }}");
        let _ = writeln!(src, "}}");
    }
    let _ = writeln!(src, "impl<T> {client}<T>");
    let _ = writeln!(src, "where");
    let _ = writeln!(
        src,
        "    T: ::tonic::client::GrpcService<::tonic::body::Body>,"
    );
    let _ = writeln!(
        src,
        "    T::Error: ::core::convert::Into<::tonic::codegen::StdError>,"
    );
    let _ = writeln!(
        src,
        "    T::ResponseBody: ::tonic::codegen::Body<Data = ::tonic::codegen::Bytes> + ::core::marker::Send + 'static,"
    );
    let _ = writeln!(
        src,
        "    <T::ResponseBody as ::tonic::codegen::Body>::Error: ::core::convert::Into<::tonic::codegen::StdError> + ::core::marker::Send,"
    );
    let _ = writeln!(src, "{{");
    let _ = writeln!(
        src,
        "    pub fn new(inner: T) -> Self {{ Self {{ inner: ::tonic::client::Grpc::new(inner) }} }}"
    );
    if free("with_origin") {
        let _ = writeln!(
            src,
            "    /// Send requests with the scheme and authority of `origin`."
        );
        let _ = writeln!(
            src,
            "    pub fn with_origin(inner: T, origin: ::tonic::codegen::http::Uri) -> Self {{ Self {{ inner: ::tonic::client::Grpc::with_origin(inner, origin) }} }}"
        );
    }
    let _ = writeln!(
        src,
        "    pub fn with_interceptor<F>(inner: T, interceptor: F) -> {client}<::tonic::service::interceptor::InterceptedService<T, F>>"
    );
    let _ = writeln!(src, "    where");
    let _ = writeln!(src, "        F: ::tonic::service::Interceptor,");
    let _ = writeln!(src, "        T::ResponseBody: ::core::default::Default,");
    let _ = writeln!(
        src,
        "        T: ::tonic::codegen::Service<::tonic::codegen::http::Request<::tonic::body::Body>, Response = ::tonic::codegen::http::Response<<T as ::tonic::client::GrpcService<::tonic::body::Body>>::ResponseBody>>,"
    );
    let _ = writeln!(
        src,
        "        <T as ::tonic::codegen::Service<::tonic::codegen::http::Request<::tonic::body::Body>>>::Error: ::core::convert::Into<::tonic::codegen::StdError> + ::core::marker::Send + ::core::marker::Sync,"
    );
    let _ = writeln!(src, "    {{");
    let _ = writeln!(
        src,
        "        {client}::new(::tonic::service::interceptor::InterceptedService::new(inner, interceptor))"
    );
    let _ = writeln!(src, "    }}");
    for (name, argument, ty) in [
        (
            "send_compressed",
            "encoding",
            "::tonic::codec::CompressionEncoding",
        ),
        (
            "accept_compressed",
            "encoding",
            "::tonic::codec::CompressionEncoding",
        ),
        ("max_decoding_message_size", "limit", "usize"),
        ("max_encoding_message_size", "limit", "usize"),
    ] {
        let _ = writeln!(
            src,
            "    pub fn {name}(mut self, {argument}: {ty}) -> Self {{ self.inner = self.inner.{name}({argument}); self }}"
        );
    }
    for m in &names.svc.methods {
        emit_client_method(src, names, m);
    }
    let _ = writeln!(src, "}}");
}

fn emit_client_method(src: &mut String, names: &Names<'_>, m: &MethodDescriptor) {
    let fn_name = names.method(m);
    let req = names.message(&m.input_type);
    let resp = names.message(&m.output_type);
    let path = names.path(m);
    let codec = service_codec_path();
    let unit_request = names.is_unit(&m.input_type, m.client_streaming);
    let unit_response = names.is_unit(&m.output_type, m.server_streaming);
    emit_method_docs(src, names, m);
    let returned = if m.server_streaming {
        format!("::tonic::Streaming<{resp}>")
    } else if unit_response {
        "()".to_string()
    } else {
        resp.clone()
    };
    let result = format!("::core::result::Result<::tonic::Response<{returned}>, ::tonic::Status>");
    if m.client_streaming {
        let _ = writeln!(
            src,
            "    pub async fn {fn_name}<S>(&mut self, request: S) -> {result}"
        );
        let _ = writeln!(
            src,
            "    where S: ::tonic::IntoStreamingRequest<Message = {req}> {{"
        );
    } else {
        let accepted = if unit_request { "()" } else { req.as_str() };
        let _ = writeln!(
            src,
            "    pub async fn {fn_name}(&mut self, request: impl ::tonic::IntoRequest<{accepted}>) -> {result} {{"
        );
    }
    let _ = writeln!(
        src,
        "        self.inner.ready().await.map_err(|e| ::tonic::Status::unknown(::std::format!(\"Service was not ready: {{}}\", e.into())))?;"
    );
    let convert = if m.client_streaming {
        "into_streaming_request()"
    } else {
        "into_request()"
    };
    let unit = if unit_request {
        format!(".map(|()| <{req} as ::core::default::Default>::default())")
    } else {
        String::new()
    };
    let _ = writeln!(src, "        let mut request = request.{convert}{unit};");
    let _ = writeln!(
        src,
        "        request.extensions_mut().insert(::tonic::GrpcMethod::new(\"{}\", \"{}\"));",
        names.svc.full_name, m.name
    );
    let call = match (m.client_streaming, m.server_streaming) {
        (false, false) => "unary",
        (true, false) => "client_streaming",
        (false, true) => "server_streaming",
        (true, true) => "streaming",
    };
    let unit = if unit_response {
        ".map(|response| response.map(|_| ()))"
    } else {
        ""
    };
    let _ = writeln!(
        src,
        "        self.inner.{call}(request, ::tonic::codegen::http::uri::PathAndQuery::from_static(\"{path}\"), {codec}::<{req}, {resp}>::default()).await{unit}"
    );
    let _ = writeln!(src, "    }}");
}

fn emit_server(src: &mut String, names: &Names<'_>) {
    let server = names.server();
    let service = &names.service;
    let full_name = &names.svc.full_name;
    if names.modules {
        emit_service_docs(src, names.svc);
    }
    emit_server_attributes(src, full_name, "");
    if names.modules {
        // Elsewhere, a build script may already derive this.
        let _ = writeln!(src, "#[derive(::core::fmt::Debug)]");
    }
    let _ = writeln!(src, "pub struct {server}<T> {{");
    let _ = writeln!(src, "    inner: ::std::sync::Arc<T>,");
    let fields = [
        (
            "accept_compression_encodings",
            "::tonic::codec::EnabledCompressionEncodings",
        ),
        (
            "send_compression_encodings",
            "::tonic::codec::EnabledCompressionEncodings",
        ),
        ("max_decoding_message_size", "::core::option::Option<usize>"),
        ("max_encoding_message_size", "::core::option::Option<usize>"),
    ];
    for (field, ty) in fields {
        let _ = writeln!(src, "    {field}: {ty},");
    }
    let _ = writeln!(src, "}}");
    let _ = writeln!(src, "impl<T> ::core::clone::Clone for {server}<T> {{");
    let _ = writeln!(src, "    fn clone(&self) -> Self {{");
    let _ = writeln!(src, "        Self {{");
    let _ = writeln!(src, "            inner: self.inner.clone(),");
    for (field, _) in fields {
        let _ = writeln!(src, "            {field}: self.{field},");
    }
    let _ = writeln!(src, "        }}");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(src, "}}");
    let _ = writeln!(src, "impl<T> {server}<T> {{");
    let _ = writeln!(
        src,
        "    pub fn new(inner: T) -> Self {{ Self::from_arc(::std::sync::Arc::new(inner)) }}"
    );
    let _ = writeln!(
        src,
        "    /// Serve a handler that the application keeps a reference to."
    );
    let _ = writeln!(
        src,
        "    pub fn from_arc(inner: ::std::sync::Arc<T>) -> Self {{"
    );
    let _ = writeln!(src, "        Self {{");
    let _ = writeln!(src, "            inner,");
    for (field, _) in fields {
        let _ = writeln!(
            src,
            "            {field}: ::core::default::Default::default(),"
        );
    }
    let _ = writeln!(src, "        }}");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(
        src,
        "    pub fn with_interceptor<F>(inner: T, interceptor: F) -> ::tonic::service::interceptor::InterceptedService<Self, F>"
    );
    let _ = writeln!(src, "    where F: ::tonic::service::Interceptor {{");
    let _ = writeln!(
        src,
        "        ::tonic::service::interceptor::InterceptedService::new(Self::new(inner), interceptor)"
    );
    let _ = writeln!(src, "    }}");
    let _ = writeln!(
        src,
        "    pub fn accept_compressed(mut self, encoding: ::tonic::codec::CompressionEncoding) -> Self {{ self.accept_compression_encodings.enable(encoding); self }}"
    );
    let _ = writeln!(
        src,
        "    pub fn send_compressed(mut self, encoding: ::tonic::codec::CompressionEncoding) -> Self {{ self.send_compression_encodings.enable(encoding); self }}"
    );
    let _ = writeln!(
        src,
        "    pub fn max_decoding_message_size(mut self, limit: usize) -> Self {{ self.max_decoding_message_size = ::core::option::Option::Some(limit); self }}"
    );
    let _ = writeln!(
        src,
        "    pub fn max_encoding_message_size(mut self, limit: usize) -> Self {{ self.max_encoding_message_size = ::core::option::Option::Some(limit); self }}"
    );
    let _ = writeln!(src, "}}");
    let mut name = format!("\"{full_name}\"");
    if names.modules {
        let _ = writeln!(src, "/// Generated gRPC service name");
        let _ = writeln!(src, "pub const SERVICE_NAME: &str = {name};");
        name = "SERVICE_NAME".to_string();
    }
    let _ = writeln!(
        src,
        "impl<T> ::tonic::server::NamedService for {server}<T> {{"
    );
    let _ = writeln!(src, "    const NAME: &'static str = {name};");
    let _ = writeln!(src, "}}");
    let _ = writeln!(
        src,
        "impl<T, B> ::tonic::codegen::Service<::tonic::codegen::http::Request<B>> for {server}<T>"
    );
    let _ = writeln!(src, "where");
    let _ = writeln!(src, "    T: self::{service},");
    let _ = writeln!(
        src,
        "    B: ::tonic::codegen::Body + ::core::marker::Send + 'static,"
    );
    let _ = writeln!(
        src,
        "    B::Error: ::core::convert::Into<::tonic::codegen::StdError> + ::core::marker::Send + 'static,"
    );
    let _ = writeln!(src, "{{");
    let _ = writeln!(
        src,
        "    type Response = ::tonic::codegen::http::Response<::tonic::body::Body>;"
    );
    let _ = writeln!(src, "    type Error = ::core::convert::Infallible;");
    let _ = writeln!(
        src,
        "    type Future = {BOX_FUTURE}Self::Response, Self::Error>> + ::core::marker::Send>>;"
    );
    let _ = writeln!(
        src,
        "    fn poll_ready(&mut self, _cx: &mut ::core::task::Context<'_>) -> ::core::task::Poll<::core::result::Result<(), Self::Error>> {{ ::core::task::Poll::Ready(::core::result::Result::Ok(())) }}"
    );
    let _ = writeln!(
        src,
        "    fn call(&mut self, req: ::tonic::codegen::http::Request<B>) -> Self::Future {{"
    );
    let _ = writeln!(src, "        let inner = self.inner.clone();");
    let _ = writeln!(
        src,
        "        let accept = self.accept_compression_encodings;"
    );
    let _ = writeln!(src, "        let send = self.send_compression_encodings;");
    let _ = writeln!(src, "        let max_dec = self.max_decoding_message_size;");
    let _ = writeln!(src, "        let max_enc = self.max_encoding_message_size;");
    let _ = writeln!(src, "        ::std::boxed::Box::pin(async move {{");
    let _ = writeln!(src, "            match req.uri().path() {{");
    for m in &names.svc.methods {
        emit_server_route(src, names, m);
    }
    let _ = writeln!(src, "                _ => {{");
    let _ = writeln!(
        src,
        "                    let mut response = ::tonic::codegen::http::Response::new(::tonic::body::Body::default());"
    );
    let _ = writeln!(
        src,
        "                    let headers = response.headers_mut();"
    );
    let _ = writeln!(
        src,
        "                    headers.insert(::tonic::Status::GRPC_STATUS, (::tonic::Code::Unimplemented as i32).into());"
    );
    let _ = writeln!(
        src,
        "                    headers.insert(::tonic::codegen::http::header::CONTENT_TYPE, ::tonic::metadata::GRPC_CONTENT_TYPE);"
    );
    let _ = writeln!(
        src,
        "                    ::core::result::Result::Ok(response)"
    );
    let _ = writeln!(src, "                }}");
    let _ = writeln!(src, "            }}");
    let _ = writeln!(src, "        }})");
    let _ = writeln!(src, "    }}");
    let _ = writeln!(src, "}}");
}

fn emit_server_route(src: &mut String, names: &Names<'_>, m: &MethodDescriptor) {
    let fn_name = names.method(m);
    let service = &names.service;
    let req = names.message(&m.input_type);
    let resp = names.message(&m.output_type);
    let path = names.path(m);
    let codec = service_codec_path();
    let (tonic_service, call) = match (m.client_streaming, m.server_streaming) {
        (false, false) => ("UnaryService", "unary"),
        (true, false) => ("ClientStreamingService", "client_streaming"),
        (false, true) => ("ServerStreamingService", "server_streaming"),
        (true, true) => ("StreamingService", "streaming"),
    };
    let request = if m.client_streaming {
        format!("::tonic::Streaming<{req}>")
    } else {
        req.clone()
    };
    let response = if m.server_streaming {
        "Self::ResponseStream"
    } else {
        &resp
    };
    let _ = writeln!(src, "                \"{path}\" => {{");
    let _ = writeln!(
        src,
        "                    struct Svc<T>(::std::sync::Arc<T>);"
    );
    let _ = writeln!(
        src,
        "                    impl<T: self::{service}> ::tonic::server::{tonic_service}<{req}> for Svc<T> {{"
    );
    let _ = writeln!(src, "                        type Response = {resp};");
    if m.server_streaming {
        let _ = writeln!(
            src,
            "                        type ResponseStream = {};",
            names.response_stream(m, "T")
        );
    }
    let _ = writeln!(
        src,
        "                        type Future = {BOX_FUTURE}::tonic::Response<{response}>, ::tonic::Status>> + ::core::marker::Send>>;"
    );
    let _ = writeln!(
        src,
        "                        fn call(&mut self, request: ::tonic::Request<{request}>) -> Self::Future {{"
    );
    let _ = writeln!(
        src,
        "                            let inner = self.0.clone();"
    );
    let receiver = if names.modules && use_arc_self() {
        "inner"
    } else {
        "&*inner"
    };
    let argument = if names.is_unit(&m.input_type, m.client_streaming) {
        "request.map(|_| ())"
    } else {
        "request"
    };
    let unit = if names.is_unit(&m.output_type, m.server_streaming) {
        format!(
            ".map(|response| response.map(|()| <{resp} as ::core::default::Default>::default()))"
        )
    } else {
        String::new()
    };
    let _ = writeln!(
        src,
        "                            ::std::boxed::Box::pin(async move {{ <T as self::{service}>::{fn_name}({receiver}, {argument}).await{unit} }})"
    );
    let _ = writeln!(src, "                        }}");
    let _ = writeln!(src, "                    }}");
    let _ = writeln!(
        src,
        "                    let mut grpc = ::tonic::server::Grpc::new({codec}::<{resp}, {req}>::default()).apply_compression_config(accept, send).apply_max_message_size_config(max_dec, max_enc);"
    );
    let _ = writeln!(
        src,
        "                    ::core::result::Result::Ok(grpc.{call}(Svc(inner), req).await)"
    );
    let _ = writeln!(src, "                }}");
}
