// Compare the native file descriptors with prost-reflect's view of protoc output.
use pbrs::DescriptorPool;
use prost_reflect::DescriptorPool as Peer;

fn main() {
    for schema in ["person", "api", "descriptor"] {
        for suffix in ["", "-src"] {
            let bytes = std::fs::read(format!("{schema}{suffix}.fds")).unwrap();
            let peer = Peer::decode(&*bytes).unwrap();
            let files = peer.file_descriptor_protos().count();
            assert_eq!(files, if schema == "api" { 4 } else { 1 });
            for pass in 1..=2 {
                let pool = DescriptorPool::from_file_descriptor_set(&bytes).unwrap();
                let mut locations = 0;
                let mut comments = 0;
                let mut detached = 0;
                for proto in peer.file_descriptor_protos() {
                    let file = pool.get_file(proto.name()).unwrap();
                    let source = proto.source_code_info.as_ref();
                    assert_eq!(source.is_some(), suffix == "-src");
                    assert_eq!(file.source_code_info().is_some(), source.is_some());
                    let Some(reference) = source else { continue };
                    let native = &file.source_code_info().unwrap().locations;
                    assert_eq!(native.len(), reference.location.len());
                    locations += native.len();
                    for (actual, expected) in native.iter().zip(&reference.location) {
                        assert_eq!(actual.path, expected.path);
                        assert_eq!(actual.span, expected.span);
                        assert_eq!(actual.leading_comments, expected.leading_comments);
                        assert_eq!(actual.trailing_comments, expected.trailing_comments);
                        assert_eq!(
                            actual.leading_detached_comments,
                            expected.leading_detached_comments
                        );
                        comments += usize::from(actual.leading_comments.is_some())
                            + usize::from(actual.trailing_comments.is_some());
                        detached += actual.leading_detached_comments.len();
                    }
                }
                println!(
                    "{schema}{suffix} pass {pass}: {files} files, {locations} locations, {comments} comments, {detached} detached"
                );
            }
        }
    }
}
