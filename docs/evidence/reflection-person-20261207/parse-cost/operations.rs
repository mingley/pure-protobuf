const CASES: [&str; 10] = ["construct", "stored_name", "empty", "unknown_only", "known_name", "person_name", "person_edit", "many_unknown", "nested", "repeated_sparse"];
#[cfg(not(feature="measure-alloc"))]
const ITERS: [u64; 10] = [100_000, 300_000, 100_000, 80_000, 50_000, 50_000, 40_000, 40_000, 35_000, 20_000];
const WIRES: [&[u8]; 10] = [
    &[], INPUT, &[], b"\xa0\x06\x29", b"\x08\x07\x12\x03old\x1a\0", INPUT, INPUT,
    b"\xa0\x06\x01\xa0\x06\x02\xa0\x06\x03\xa0\x06\x04\xa0\x06\x05\xa0\x06\x06\xa0\x06\x07\xa0\x06\x08",
    b"\x32\x07\x0a\x02NY\xa0\x06\x29\xa0\x06\x2a",
    b"\x22\x01a\x22\x01b\x22\x01c\x82\x01\x05\x0a\x01k\x10\x09",
];

struct Inputs {
    pool: Arc<DescriptorPool>,
    desc: Arc<pbrs::MessageDescriptor>,
    name: u32,
    peer: prost_reflect::MessageDescriptor,
    peer_name: prost_reflect::FieldDescriptor,
    native_stored: DynamicMessage,
    peer_stored: PeerMessage,
}
impl Inputs {
    fn new(fds: &[u8]) -> Self {
        let pool = Arc::new(DescriptorPool::from_file_descriptor_set(fds).unwrap());
        let desc = pool.get_message("example.Person").unwrap();
        let name = desc.field_by_name("name").unwrap().number;
        let peer = PeerPool::decode(fds).unwrap().get_message_by_name("example.Person").unwrap();
        let peer_name = peer.get_field_by_name("name").unwrap();
        let native_stored = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), INPUT).unwrap();
        let peer_stored = PeerMessage::decode(peer.clone(), INPUT).unwrap();
        Self {pool, desc, name, peer, peer_name, native_stored, peer_stored}
    }
    fn native_parse(&self, wire: &[u8]) -> DynamicMessage {
        DynamicMessage::parse_with_pool(self.desc.clone(), Some(self.pool.clone()), wire).unwrap()
    }
    fn native_read(&self, message: &DynamicMessage) {
        let Some(Value::String(s)) = message.get_singular(self.name) else {panic!("missing name")};
        black_box(s.as_bytes());
    }
    fn peer_read(&self, message: &PeerMessage) {
        let v = message.get_field(&self.peer_name);
        let PeerValue::String(s) = v.as_ref() else {panic!("missing name")};
        black_box(s.as_bytes());
    }
    fn check(&self) {
        for (i, wire) in WIRES.iter().enumerate() {
            let native = self.native_parse(wire);
            let peer = PeerMessage::decode(self.peer.clone(), *wire).unwrap();
            let a = native.serialize().unwrap();
            let b = peer.encode_to_vec();
            assert_eq!(a, *wire, "native {}", CASES[i]);
            assert_eq!(b, *wire, "peer {}", CASES[i]);
            assert_eq!(self.native_parse(&b), native);
            assert_eq!(PeerMessage::decode(self.peer.clone(), &a[..]).unwrap(), peer);
            assert!(Arc::ptr_eq(native.pool().unwrap(), &self.pool));
            assert!(Arc::ptr_eq(native.descriptor(), &self.desc));
        }
        let m = self.native_parse(WIRES[8]);
        let Some(Value::Message(child)) = m.get_singular(6) else {panic!("missing address")};
        assert!(Arc::ptr_eq(child.pool().unwrap(), &self.pool));
        assert_eq!(child.get_singular(1), Some(&Value::String("NY".into())));
        assert_eq!(child.unknown_fields().fields.as_slice().len(), 1);
        assert_eq!(m.unknown_fields().fields.as_slice().len(), 1);
        assert_eq!(self.native_parse(WIRES[7]).unknown_fields().fields.as_slice().len(), 8);
        let m = self.native_parse(WIRES[9]);
        assert_eq!(m.get_repeated(4).unwrap().len(), 3);
        assert_eq!(m.get_map(16).unwrap().len(), 1);
    }
    #[inline(never)]
    fn batch(&self, stage: usize, native: bool, n: u64) {
        let wire = WIRES[stage];
        match (native, stage) {
            (true, 0) => for _ in 0..n {let mut m=DynamicMessage::new(self.desc.clone()); m.set_pool(self.pool.clone()); black_box(m);},
            (false, 0) => for _ in 0..n {black_box(PeerMessage::new(self.peer.clone()));},
            (true, 1) => for _ in 0..n {self.native_read(black_box(&self.native_stored));},
            (false, 1) => for _ in 0..n {self.peer_read(black_box(&self.peer_stored));},
            (true, 4|5) => for _ in 0..n {self.native_read(&self.native_parse(black_box(wire)));},
            (false, 4|5) => for _ in 0..n {self.peer_read(&PeerMessage::decode(self.peer.clone(), black_box(wire)).unwrap());},
            (true, 6) => for _ in 0..n {let mut m=self.native_parse(black_box(wire));m.set(self.name,Value::String(black_box("Ada").into()));black_box(m.serialize().unwrap());},
            (false, 6) => for _ in 0..n {let mut m=PeerMessage::decode(self.peer.clone(),black_box(wire)).unwrap();m.set_field(&self.peer_name,PeerValue::String(black_box("Ada").into()));black_box(m.encode_to_vec());},
            (true, _) => for _ in 0..n {black_box(self.native_parse(black_box(wire)));},
            (false, _) => for _ in 0..n {black_box(PeerMessage::decode(self.peer.clone(), black_box(wire)).unwrap());},
        }
    }
}
// Linux CLOCK_PROCESS_CPUTIME_ID, independently of elapsed wall time.
#[cfg(not(feature="measure-alloc"))]
fn cpu_ns() -> u64 {
    #[repr(C)] struct Time { sec: std::ffi::c_long, nsec: std::ffi::c_long }
    unsafe extern "C" { fn clock_gettime(clock: std::ffi::c_int, time: *mut Time) -> std::ffi::c_int; }
    let mut t=Time{sec:0,nsec:0};
    assert_eq!(unsafe {clock_gettime(2,&mut t)}, 0);
    t.sec as u64*1_000_000_000 + t.nsec as u64
}
#[cfg(feature="measure-alloc")] mod alloc_counts;
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let bytes=std::fs::read(&args[1]).unwrap();
    verify(&bytes);
    let inputs=Inputs::new(&bytes);
    inputs.check();
    #[cfg(feature="measure-alloc")] alloc_counts::measure(&inputs);
    #[cfg(not(feature="measure-alloc"))]
    if args.len()>2 {
        let native = match args[2].as_str() {"native"=>true, "peer"=>false, "verify"=>return, _=>panic!()};
        let block:usize=args[3].parse().unwrap();
        for i in 0..CASES.len() {inputs.batch(i,native,ITERS[i]/10);}
        for pos in 0..CASES.len() {
            let i=(pos+block)%CASES.len();
            let start=Instant::now(); let cpu=cpu_ns();
            inputs.batch(i,native,ITERS[i]);
            let cpu=cpu_ns()-cpu; let ns=start.elapsed().as_nanos();
            println!("{pos},{},{},{cpu},{ns}",CASES[i],ITERS[i]);
        }
    }
    inputs.check();
}
