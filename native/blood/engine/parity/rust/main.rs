#![allow(dead_code,unused_imports)]
use std::io::{BufRead,Write};
pub mod opennow_streamer_protocol{pub mod log{use std::cell::RefCell;thread_local!{pub static L:RefCell<Vec<String>>=const{RefCell::new(Vec::new())}}pub fn log_line(l:&str,a:&str,m:&str){L.with(|x|x.borrow_mut().push(format!("{l} {a} {m}")))}}}
pub mod opennow_streamer_transport{pub mod nvst{pub const MAX_NVST_VIDEO_PEER_PORTS:u16=16;}#[path="policy.rs"] mod policy;pub use policy::*;}
pub mod opennow_streamer_platform{pub use crate::MediaStreamConfig; pub use crate::session::DecodeTimingsReport;}
pub struct Session{pub session_id:String,pub extra:serde_json::Map<String,serde_json::Value>}
pub struct SessionContext{pub session:Session,pub settings:serde_json::Value}
#[derive(Clone,Copy,Default)]pub struct Q(pub bool,pub bool);
impl Q{pub fn bit_depth(self)->u8{if self.0{10}else{8}}pub fn is_444(self)->bool{self.1}}
#[derive(Clone,Copy,Default)]pub struct MediaStreamConfig{pub color_quality:Q,pub hdr:bool,pub width:u32,pub height:u32,pub fps:u32,pub bitrate_bps:u32}
mod rtsp; mod session;
fn main(){let out=std::io::stdout();let mut out=std::io::BufWriter::new(out.lock());for line in std::io::stdin().lock().lines(){let c:serde_json::Value=serde_json::from_str(&line.unwrap()).unwrap();let v=rtsp::run(&c);let l=opennow_streamer_protocol::log::L.with(|x|std::mem::take(&mut*x.borrow_mut()));writeln!(out,"{}",serde_json::json!([v,l])).unwrap();}}
