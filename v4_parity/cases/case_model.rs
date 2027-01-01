//! Random programs. Every step also runs on a plain Rust model, so an edit
//! that leaks into another message or gets lost shows up at once.
use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;
use unittest_rust_proto::*;

#[derive(Clone, Debug, Default, PartialEq)]
struct Model {
    child: Option<Box<Model>>,
    children: Vec<Model>,
    payload: Option<Payload>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Payload {
    number: Option<i32>,
    text: Option<String>,
    numbers: Vec<i64>,
    texts: Vec<Vec<u8>>,
    choice: Choice,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Choice {
    #[default]
    None,
    Number(u32),
    Text(String),
    Message(i32),
}

fn read(m: NestedTestAllTypesView<'_>) -> Model {
    Model {
        child: m.has_child().then(|| Box::new(read(m.child()))),
        children: m.repeated_child().iter().map(read).collect(),
        payload: m.has_payload().then(|| read_payload(m.payload())),
    }
}

fn read_payload(m: TestAllTypesView<'_>) -> Payload {
    use test_all_types::OneofFieldCase;
    Payload {
        number: m.has_optional_int32().then(|| m.optional_int32()),
        text: m
            .has_optional_string()
            .then(|| m.optional_string().to_string()),
        numbers: m.repeated_int64().iter().collect(),
        texts: m.repeated_bytes().iter().map(<[u8]>::to_vec).collect(),
        choice: match m.oneof_field_case() {
            OneofFieldCase::OneofUint32 => Choice::Number(m.oneof_uint32()),
            OneofFieldCase::OneofString => Choice::Text(m.oneof_string().to_string()),
            OneofFieldCase::OneofNestedMessage => Choice::Message(m.oneof_nested_message().bb()),
            _ => Choice::None,
        },
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as usize % n
    }

    fn text(&mut self) -> String {
        let len = [0, 1, 7, 15, 16, 17, 40, 300][self.below(8)];
        "abcdefghij"
            .chars()
            .cycle()
            .skip(self.below(10))
            .take(len)
            .collect()
    }
}

fn edit_payload(mut m: TestAllTypesMut<'_>, model: &mut Payload, r: &mut Random) {
    match r.below(14) {
        0 | 1 => {
            let v = r.below(1 << 31) as i32;
            m.set_optional_int32(v);
            model.number = Some(v);
        }
        2 => {
            m.clear_optional_int32();
            model.number = None;
        }
        3 | 4 => {
            let v = r.text();
            m.set_optional_string(v.as_str());
            model.text = Some(v);
        }
        5 => {
            m.clear_optional_string();
            model.text = None;
        }
        6 => {
            for _ in 0..r.below(20) {
                let v = r.below(1 << 31) as i64 - 9;
                m.repeated_int64_mut().push(v);
                model.numbers.push(v);
            }
        }
        7 if !model.numbers.is_empty() => {
            let at = r.below(model.numbers.len());
            m.repeated_int64_mut().set(at, -1);
            model.numbers[at] = -1;
        }
        8 => {
            for _ in 0..r.below(5) {
                let v = r.text().into_bytes();
                m.repeated_bytes_mut().push(v.as_slice());
                model.texts.push(v);
            }
        }
        9 if !model.texts.is_empty() => {
            let (at, v) = (r.below(model.texts.len()), r.text().into_bytes());
            m.repeated_bytes_mut().set(at, v.as_slice());
            model.texts[at] = v;
        }
        10 => {
            m.repeated_int64_mut().clear();
            m.repeated_bytes_mut().clear();
            model.numbers.clear();
            model.texts.clear();
        }
        11 => {
            m.set_oneof_uint32(5);
            model.choice = Choice::Number(5);
        }
        12 => {
            let v = r.text();
            m.set_oneof_string(v.as_str());
            model.choice = Choice::Text(v);
        }
        13 => {
            m.set_oneof_nested_message(proto!(test_all_types::NestedMessage { bb: 6 }));
            model.choice = Choice::Message(6);
        }
        _ => {}
    }
}

/// Walk down to a random message, then change it. `other` is a second message.
fn edit(
    mut m: NestedTestAllTypesMut<'_>,
    model: &mut Model,
    other: (&NestedTestAllTypes, &Model),
    r: &mut Random,
) {
    match r.below(12) {
        0..=2 if model.child.is_some() => {
            return edit(m.child_mut(), model.child.as_mut().unwrap(), other, r);
        }
        3 | 4 if !model.children.is_empty() => {
            let at = r.below(model.children.len());
            return edit(
                m.repeated_child_mut().get_mut(at).unwrap(),
                &mut model.children[at],
                other,
                r,
            );
        }
        5 => {
            m.set_child(other.0.as_view());
            model.child = Some(Box::new(other.1.clone()));
        }
        6 => {
            m.repeated_child_mut().push(other.0.clone());
            model.children.push(other.1.clone());
        }
        7 => match r.below(6) {
            0 => {
                m.clear_child();
                model.child = None;
            }
            1 => {
                m.repeated_child_mut().clear();
                model.children.clear();
            }
            2 => {
                m.clear_payload();
                model.payload = None;
            }
            3 => {
                m.clear();
                *model = Model::default();
            }
            _ => {
                m.child_mut();
                model.child.get_or_insert_default();
            }
        },
        _ => edit_payload(m.payload_mut(), model.payload.get_or_insert_default(), r),
    }
}

fn size(m: &Model) -> usize {
    1 + m.child.as_deref().map_or(0, size) + m.children.iter().map(size).sum::<usize>()
}

#[gtest]
fn random_programs_match_the_model() {
    for seed in 1..=if cfg!(miri) { 1 } else { 60 } {
        let mut r = Random(seed);
        let mut all: Vec<(NestedTestAllTypes, Model)> =
            (0..4).map(|_| Default::default()).collect();
        for step in 0..250 {
            let (i, j) = (r.below(4), r.below(4));
            match r.below(12) {
                0 => all[i] = all[j].clone(),
                1 => all.swap(i, j),
                2 => {
                    // Continue from a fresh parse, which may be lazy.
                    let wire = all[i].0.serialize().unwrap();
                    all[i].0 = NestedTestAllTypes::parse(&wire).unwrap();
                    assert_eq!(all[i].0.serialize().unwrap(), wire);
                }
                3 => {
                    let wire = all[i].0.serialize().unwrap();
                    let model = all[i].1.clone();
                    all[j].0.clear_and_parse(&wire).unwrap();
                    all[j].1 = model;
                }
                4 if i != j => {
                    // Move a child from one message to another.
                    let mut from = std::mem::take(&mut all[i]);
                    all[j].0.child_mut().take_from(from.0.child_mut());
                    let part = from.1.child.replace(Box::default()).unwrap_or_default();
                    all[j].1.child = Some(part);
                    if r.below(2) == 0 {
                        all[i] = from;
                    }
                }
                5 if i != j => {
                    let (m, model) = all[i].clone();
                    if size(&model) < 200 {
                        all[j].0.set_child(m);
                        all[j].1.child = Some(Box::new(model));
                    }
                }
                _ => {
                    let other = all[j].clone();
                    let other = if size(&other.1) < 40 {
                        other
                    } else {
                        Default::default()
                    };
                    let (m, model) = &mut all[i];
                    edit(m.as_mut(), model, (&other.0, &other.1), &mut r);
                    if size(model) > 1000 {
                        all[i] = Default::default();
                    }
                }
            }
            for (m, model) in &all {
                assert_eq!(read(m.as_view()), *model, "seed {seed}, step {step}");
            }
        }
        for (m, model) in &all {
            let back = NestedTestAllTypes::parse(&m.serialize().unwrap()).unwrap();
            assert_eq!(read(back.as_view()), *model, "seed {seed}");
        }
    }
}
