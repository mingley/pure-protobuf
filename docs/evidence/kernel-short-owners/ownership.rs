use super::{Batch, edit, generated::Holder};
use protobuf::{Clear, Parse, Serialize, TakeFrom};

fn field(out: &mut Vec<u8>, tag: u8, payload: &[u8]) {
    out.push(tag);
    let mut len = payload.len();
    while len >= 128 {
        out.push((len as u8) | 128);
        len >>= 7;
    }
    out.push(len as u8);
    out.extend_from_slice(payload);
}

#[derive(Clone)]
struct Fields {
    values: Vec<Vec<u8>>,
    labels: Vec<String>,
}

impl Fields {
    fn generated(widths: &[usize], seed: u8) -> Self {
        let mut values = Vec::new();
        let mut labels = Vec::new();
        for (i, &width) in widths.iter().enumerate() {
            // Include invalid UTF-8 in bytes and multibyte UTF-8 in strings.
            values.push(vec![0xff - (i as u8 + seed) % 16; width]);
            let mut label = String::new();
            if width >= 2 {
                label.push(if seed == 0 { 'λ' } else { 'μ' });
            }
            let ch = char::from(b'a' + (i as u8 + seed) % 26);
            label.extend(std::iter::repeat_n(ch, width - label.len()));
            labels.push(label);
        }
        Self { values, labels }
    }

    fn wire(&self) -> Vec<u8> {
        let mut wire = Vec::new();
        for value in &self.values {
            field(&mut wire, 10, value);
        }
        for label in &self.labels {
            field(&mut wire, 18, label.as_bytes());
        }
        wire
    }

    fn check(&self, msg: &Batch) {
        let wire = self.wire();
        assert_eq!(msg.serialized_len(), wire.len());
        assert_eq!(msg.serialize().unwrap(), wire);
        assert_eq!(msg.values().len(), self.values.len());
        assert_eq!(msg.labels().len(), self.labels.len());
        for (i, value) in self.values.iter().enumerate() {
            assert_eq!(msg.values().get(i).unwrap(), value.as_slice());
            assert_eq!(
                msg.labels().get(i).unwrap().as_bytes(),
                self.labels[i].as_bytes()
            );
        }
        for i in [self.values.len(), usize::MAX] {
            assert!(msg.values().get(i).is_none());
            assert!(msg.labels().get(i).is_none());
        }
    }
}

#[test]
fn two_edited_generations_outlive_donors_and_fused_arenas() {
    let widths: Vec<_> = (0..=17).chain([127, 128, 255, 512]).collect();
    let mut fields = Fields::generated(&widths, 0);
    let mut donor = Batch::parse(&fields.wire()).unwrap();
    let incoming = Fields::generated(&widths, 5);
    edit(&mut donor, &Batch::parse(&incoming.wire()).unwrap(), 2);
    for i in (0..widths.len()).step_by(2) {
        fields.values[i].clone_from(&incoming.values[i]);
        fields.labels[i].clone_from(&incoming.labels[i]);
    }
    fields.check(&donor);
    for generation in 0..2 {
        let first = donor.clone();
        donor.values_mut().clear();
        donor.labels_mut().set(1, "changed");
        drop(donor);
        fields.check(&first);

        // Push consumes the generated child and fuses its arena. Keep a
        // peer in the parent so the child does not own the first slot.
        let mut parent = Holder::new();
        parent.children_mut().push(Batch::new());
        parent.children_mut().push(first);
        let index = generation + 1;
        {
            let mut items = parent.children_mut();
            let mut child = items.get_mut(1).unwrap();
            child.values_mut().set(index, b"\xff\x00".as_slice());
            child.labels_mut().set(index, "λ");
        }
        fields.values[index] = vec![0xff, 0];
        fields.labels[index] = "λ".to_string();
        let copy = parent.children().get(1).unwrap().to_owned();
        parent
            .children_mut()
            .get_mut(1)
            .unwrap()
            .values_mut()
            .clear();
        drop(parent);
        fields.check(&copy);
        donor = copy;
        // Preserve one genuine edit for the next clone even when the
        // candidate compressed the previous generation back into a run.
        donor.values_mut().set(index, b"".as_slice());
        fields.values[index].clear();
        donor.labels_mut().set(index, "");
        fields.labels[index].clear();
    }
    let mut target = Batch::new();
    target.take_from(donor.as_mut());
    assert_eq!(donor.serialize().unwrap(), []);
    drop(donor);
    fields.check(&target);
    target.clear();
    assert_eq!(target.serialize().unwrap(), []);
}

#[test]
fn empty_singleton_and_partial_replacements_keep_independent_slots() {
    for widths in [vec![], vec![0], vec![1], vec![0; 8], vec![7, 8, 9, 16, 17]] {
        let fields = Fields::generated(&widths, 0);
        for stride in [0, 1, 2, 8] {
            let mut donor = Batch::parse(&fields.wire()).unwrap();
            let other = Batch::parse(&fields.wire()).unwrap();
            edit(&mut donor, &other, stride);
            drop(other);
            let mut copy = donor.clone();
            let grandchild = copy.clone();
            copy.values_mut().clear();
            copy.labels_mut().clear();
            copy.values_mut().push(b"tail".as_slice());
            copy.labels_mut().push("end");
            fields.check(&donor);
            drop((donor, copy));
            fields.check(&grandchild);
        }
    }
}

#[test]
fn malformed_suffixes_fail_and_long_boundaries_round_trip() {
    let mut wire = Fields::generated(&[0, 1, 16, 17, 127, 128], 0).wire();
    for suffix in [&[10, 2, 255][..], &[18, 1, 255], &[10, 128], &[18, 2, 206]] {
        let len = wire.len();
        wire.extend(suffix);
        assert!(Batch::parse(&wire).is_err());
        wire.truncate(len);
    }
    if !cfg!(miri) {
        let fields = Fields::generated(&[1, 16383, 16384, 1], 0);
        let mut donor = Batch::parse(&fields.wire()).unwrap();
        donor.values_mut().set(0, fields.values[0].as_slice());
        donor.labels_mut().set(3, fields.labels[3].as_str());
        let copy = donor.clone();
        drop(donor);
        fields.check(&copy);
    }
}
