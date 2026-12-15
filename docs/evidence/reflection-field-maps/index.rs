// Immutable consumer-side snapshots. All three sets of keys are independent.
use pbrs::{
    Cardinality, DescriptorPool, FieldDescriptor as Field, FieldType, MessageDescriptor as Desc,
    Presence,
};
use std::{collections::BTreeMap, env, fs, hint::black_box, sync::Arc};
#[cfg(feature = "measure-alloc")]
#[path = "../src/meter.rs"]
mod meter;

struct Flat {
    fields: Box<[(u32, Field)]>,
    proto: Box<[(String, u32)]>,
    json: Box<[(String, u32)]>,
}

fn sorted<K: Clone, V: Clone>(source: &BTreeMap<K, V>) -> Box<[(K, V)]> {
    source.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

impl Flat {
    fn copy(d: &Desc) -> Self {
        Self {
            fields: sorted(&d.fields),
            proto: sorted(&d.fields_by_name),
            json: sorted(&d.fields_by_json_name),
        }
    }
    fn id(entries: &[(String, u32)], key: &str) -> Option<u32> {
        entries
            .binary_search_by(|e| e.0.as_str().cmp(key))
            .ok()
            .map(|i| entries[i].1)
    }
    fn field(&self, number: u32) -> Option<&Field> {
        self.fields
            .binary_search_by_key(&number, |f| f.0)
            .ok()
            .map(|i| &self.fields[i].1)
    }
    fn name(&self, name: &str) -> Option<&Field> {
        let key = name
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(name);
        let proto = |s: &str| Self::id(&self.proto, s);
        let id = proto(key)
            .or_else(|| Self::id(&self.json, key))
            .or_else(|| proto(&key.to_ascii_lowercase()))
            .or_else(|| {
                key.rsplit('.')
                    .next()
                    .and_then(|s| proto(s).or_else(|| proto(&s.to_ascii_lowercase())))
            })?;
        self.field(id)
    }
}

fn fixture(width: u32) -> Desc {
    let mut builder = Desc::builder("study.Sample");
    for n in 1..=width {
        let mut f = Field::new(
            format!("read_{n}"),
            n,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Explicit,
        );
        f.json_name = format!("read{n}");
        builder = builder.field(f);
    }
    builder.build()
}

fn collisions() -> Desc {
    let mut d = fixture(3);
    // Exact protobuf names beat JSON names. An unknown target stops fallback.
    d.fields_by_json_name.insert("read_1".into(), 2);
    d.fields_by_name.insert("sample.read_3".into(), 2);
    d.fields_by_name.insert("stale".into(), 99);
    d.fields_by_json_name.insert("stale".into(), 1);
    let copy = Flat::copy(&d);
    for (key, expected) in [
        ("read_1", Some(1)),
        ("read2", Some(2)),
        ("READ_2", Some(2)),
        ("[sample.read_3]", Some(2)),
        ("sample.READ_3", Some(2)),
        ("other.READ_3", Some(3)),
        ("missing", None),
        ("stale", None),
    ] {
        assert_eq!(d.field_by_name(key).map(|f| f.number), expected);
        assert_eq!(copy.name(key).map(|f| f.number), expected);
    }
    let mut pool = DescriptorPool::new();
    let original = pool.register_message(d.clone());
    let sibling = pool.clone();
    d.fields_by_name.insert("read_1".into(), 3);
    let replacement = pool.register_message(d);
    assert!(!Arc::ptr_eq(&original, &replacement));
    let old = sibling.get_message("study.Sample").unwrap();
    assert!(Arc::ptr_eq(&original, &old));
    assert_eq!(old.field_by_name("read_1").unwrap().number, 1);
    assert_eq!(copy.name("read_1").unwrap().number, 1);
    assert_eq!(Flat::copy(&replacement).name("read_1").unwrap().number, 3);
    (*original).clone()
}

fn roots(input: &str) -> Vec<Arc<Desc>> {
    if input == "collision" {
        return vec![Arc::new(collisions())];
    }
    if let Ok(n) = input.parse() {
        return vec![Arc::new(fixture(n))];
    }
    let bytes = fs::read(format!("{input}.fds")).unwrap();
    let pool = DescriptorPool::from_file_descriptor_set(&bytes).unwrap();
    pool.collect_names()
        .iter()
        .map(|n| pool.get_message(n).unwrap())
        .collect()
}

#[cfg(feature = "measure-alloc")]
fn bytes<T>(build: impl FnOnce() -> T) -> u64 {
    let mut value = None;
    let (_, used, freed) = meter::batch(|| value = Some(build()));
    let held = used - freed;
    assert_eq!(meter::batch(|| drop(value)), (0, 0, held));
    held
}

#[cfg(feature = "measure-alloc")]
fn layout(roots: &[Arc<Desc>]) {
    // Count shared child descriptors once, even when several root fields point at them.
    let mut seen = std::collections::BTreeSet::new();
    let mut queue = roots.to_vec();
    let mut i = 0;
    while i < queue.len() {
        let d = queue[i].clone();
        i += 1;
        if !seen.insert(Arc::as_ptr(&d)) {
            continue;
        }
        queue.extend(d.fields.values().filter_map(|f| f.message.clone()));
        let level = if i <= roots.len() { "root" } else { "link" };
        let maps = [
            bytes(|| d.fields.clone()),
            bytes(|| d.fields_by_name.clone()),
            bytes(|| d.fields_by_json_name.clone()),
        ];
        let flat = [
            bytes(|| sorted(&d.fields)),
            bytes(|| sorted(&d.fields_by_name)),
            bytes(|| sorted(&d.fields_by_json_name)),
        ];
        assert_eq!(flat.iter().sum::<u64>(), bytes(|| Flat::copy(&d)));
        println!(
            "{level} {} {} {maps:?} {flat:?}",
            d.full_name,
            d.fields.len()
        );
    }
}

enum Key {
    Number(u32),
    Name(String),
}

trait Lookup {
    fn lookup(&self, key: &Key) -> Option<&Field>;
}
impl Lookup for Desc {
    fn lookup(&self, key: &Key) -> Option<&Field> {
        match key {
            Key::Number(n) => self.field(*n),
            Key::Name(s) => self.field_by_name(s),
        }
    }
}
impl Lookup for Flat {
    fn lookup(&self, key: &Key) -> Option<&Field> {
        match key {
            Key::Number(n) => self.field(*n),
            Key::Name(s) => self.name(s),
        }
    }
}

type Queries = Vec<(usize, Key)>;
fn queries(roots: &[Arc<Desc>], snapshots: &[Arc<Flat>]) -> BTreeMap<&'static str, Queries> {
    let mut cases = BTreeMap::<_, Queries>::new();
    let mut add = |name, i, q| cases.entry(name).or_default().push((i, q));
    for (i, d) in roots.iter().enumerate() {
        add("missing-number", i, Key::Number(0));
        add("missing-name", i, Key::Name("__unknown__".into()));
        for &n in d.fields.keys() {
            add("number", i, Key::Number(n))
        }
        for (k, n) in &d.fields_by_name {
            let kind = if d.fields.get(n).is_some_and(|f| f.name == *k) {
                "proto"
            } else {
                "alias"
            };
            add(kind, i, Key::Name(k.clone()));
            if k.contains('.') {
                add("bracket", i, Key::Name(format!("[{k}]")))
            }
        }
        for k in d.fields_by_json_name.keys() {
            let case = match d.fields_by_name.get(k) {
                Some(id) if d.fields_by_json_name[k] != *id => "collision",
                Some(_) => continue,
                None => "json",
            };
            add(case, i, Key::Name(k.clone()));
        }
    }
    for (name, keys) in &mut cases {
        // Repeat a deterministic permutation. Include every key before wrapping.
        let mut seed = 17u64;
        for i in (1..keys.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            keys.swap(i, (seed >> 32) as usize % (i + 1));
        }
        for (idx, key) in keys {
            let reference = roots[*idx].lookup(key);
            let other = snapshots[*idx].lookup(key);
            assert_eq!(
                reference.map(|f| (f.number, &f.name)),
                other.map(|f| (f.number, &f.name))
            );
            assert_eq!(
                reference.is_none(),
                name.starts_with("missing") || matches!(key,Key::Name(s) if s=="stale")
            );
        }
    }
    cases
}

#[inline(never)]
fn batch(n: usize, action: &dyn Fn(usize)) {
    for i in 0..n {
        action(i)
    }
}

fn bench<T: Lookup>(maps: &[Arc<T>], cases: &BTreeMap<&str, Queries>, mode: &str) {
    for (label, keys) in cases {
        assert!(keys.len() <= 4096);
        let action = |i: usize| {
            let (idx, key) = &keys[i % keys.len()];
            black_box(maps[*idx].lookup(black_box(key)));
        };
        for i in 0..4096 {
            action(i)
        }
        #[cfg(feature = "measure-alloc")]
        {
            assert_eq!(mode, "alloc");
            let (calls, bytes, returned) = meter::batch(|| batch(4096, &action));
            assert_eq!(bytes, returned);
            println!("{label} {} {calls} {bytes}", keys.len());
        }
        #[cfg(not(feature = "measure-alloc"))]
        match mode {
            "cost" => {
                batch(4096, &action);
                println!("{label} {}", keys.len())
            }
            "time" => {
                let mut samples = Vec::with_capacity(4096);
                let start = clock();
                batch(65536, &action);
                let cpu = clock() - start;
                for i in 0..4096 {
                    let t = std::time::Instant::now();
                    action(i);
                    samples.push(t.elapsed().as_nanos());
                }
                samples.sort_unstable();
                println!(
                    "{label} {} {cpu} {} {}",
                    keys.len(),
                    samples[2047],
                    samples[4055]
                );
            }
            _ => panic!("unknown mode"),
        }
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let input = roots(&args[2]);
    #[cfg(feature = "measure-alloc")]
    if args[1] == "layout" {
        layout(&input);
        return;
    }
    let flat: Vec<_> = input.iter().map(|d| Arc::new(Flat::copy(d))).collect();
    let cases = queries(&input, &flat);
    match args[3].as_str() {
        "maps" => bench(&input, &cases, &args[1]),
        "flat" => bench(&flat, &cases, &args[1]),
        _ => panic!("unknown layout"),
    }
}
