fn build(n: usize, payload: &[u8])->Outer {
    let mut value=Outer::default();
    for _ in 0..n {
        value.children_mut().push(Batch::parse(payload).unwrap());
    }
    value
}
fn main() {
    let n=std::env::args().nth(2).unwrap().parse().unwrap();
    let data=std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let warm=build(n,&data);
    assert_eq!(warm.children().len(),n);
    for i in 0..n {
        assert_eq!(warm.children().get(i).unwrap().serialize().unwrap(),data);
    }
    drop(warm);
    measure(||build(n,&data));
}
