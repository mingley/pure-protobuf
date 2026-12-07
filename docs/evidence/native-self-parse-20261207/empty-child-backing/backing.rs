use pbrs::Parse;
#[allow(dead_code,unused,nonstandard_style,clippy::all)]
mod old{include!("original.rs");}
#[allow(dead_code,unused,nonstandard_style,clippy::all)]
mod trial{include!("narrow.rs");}
macro_rules! inspect {($m:ident,$buf:expr)=>{{
 let mut parent = $m::Node::new();let mut slot=None;let mut off=0;
 let ok=parent.merge_inner($buf,&mut slot,&mut off,0,true,None).is_ok();
 let n=if parent.has_child(){Some(parent.child().n())}else{None};
 (ok,off,n,slot.map(|b|b.as_slice().len()))
}}}
fn main(){
 for (name,bytes) in [("empty only",&[18,0][..]),("empty then malformed",&[18,0,18,3,8,3,8][..]),("nonempty malformed",&[18,2,18,1][..]),("nonempty valid",&[18,2,8,3][..])]{
   let before=inspect!(old,bytes);let after=inspect!(trial,bytes);
   assert_eq!((&before.0,&before.1,&before.2),(&after.0,&after.1,&after.2));
   assert_eq!(old::Node::parse(bytes).is_ok(),trial::Node::parse(bytes).is_ok());
   println!("{name}: shipping={before:?} candidate={after:?}");
 }
}
