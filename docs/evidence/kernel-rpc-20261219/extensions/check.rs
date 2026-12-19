use pbrs::{DescriptorPool, DynamicMessage, Serialize};
use std::sync::Arc;

fn outcome(msg: Result<DynamicMessage, pbrs::ParseError>) -> String {
    match msg {
        Ok(msg) => msg.serialize().unwrap().len().to_string(),
        Err(_) => "error".into(),
    }
}

fn main() {
    let load = |path| {
        Arc::new(DescriptorPool::from_file_descriptor_set(&std::fs::read(path).unwrap()).unwrap())
    };
    let google = load("vendor/google/conformance_fds.bin");
    let alias_path = std::env::args().nth(2).unwrap();
    let aliases = load(&alias_path);
    let mut checked = 0;
    let data = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    for line in data.lines().skip(1) {
        let mut row = line.split(',');
        let host = row.next().unwrap();
        let key = row.next().unwrap();
        let pool = if host == "alias.Host" {
            &aliases
        } else {
            &google
        };
        let desc = pool.get_message(host).unwrap();
        for ignore in [false, true] {
            let msg = DynamicMessage::from_json_with_pool(
                desc.clone(),
                Some(pool.clone()),
                &format!(r#"{{"{key}":"ok"}}"#),
                ignore,
            );
            assert_eq!(
                outcome(msg),
                row.next().unwrap(),
                "{host} {key} JSON skip={ignore}"
            );
            checked += 1;
        }
        let msg =
            DynamicMessage::from_text_with_pool(desc, Some(pool.clone()), &format!("{key}: 'ok'"));
        assert_eq!(outcome(msg), row.next().unwrap(), "{host} {key} text");
        checked += 1;
        assert_eq!(row.next(), None);
    }
    assert_eq!(checked, 54);
    println!("{checked} extension and field name controls agree with pinned C++");
}
