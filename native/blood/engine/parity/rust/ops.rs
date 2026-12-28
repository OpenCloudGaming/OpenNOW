
fn o(v:&Value)->Option<&str>{v.as_str()}
fn e(x:NvstRtspError)->Value{json!({"code":x.code,"message":x.message})}
fn r<T:serde::Serialize>(x:Result<T,NvstRtspError>)->Value{match x{Ok(v)=>json!({"ok":v}),Err(x)=>json!({"err":e(x)})}}
pub fn run(c:&Value)->Value{
 let s=|i:usize|c[i].as_str().unwrap_or("");
 match s(0){
 "attr"=>json!(sdp_attribute(s(1),s(2))),"control"=>json!(media_control(s(1),"video")),"shape"=>json!(describe_media_shape(s(1))),
 "hid"=>json!(parse_hid_device_mask(s(1))),"size"=>r(qos_messages_size(s(1))),"candidates"=>json!(video_setup_candidates(s(1),s(2))),
 "peer"=>json!(parse_video_peer(s(1))),"hex"=>json!(increment_hex(s(1))),
 "ufrag"=>json!(resolve_remote_ufrag(o(&c[1]),o(&c[2]),o(&c[3]),c[4].as_u64().unwrap() as u8)),
 "natt"=>json!(bundle_natt_username(s(1))),"key"=>json!(runtime_key(s(1))),
 "qos"=>{let q=video_qos_offers(s(1));let mut h=json!({});q.add_to_handoff(&mut h);json!([h,r(q.validate()),r(q.pacing_feedback_mode(s(1))),q.uses_v5_timings()])}
 "negotiate"=>{let mut h=json!({});let x=negotiated_announce(s(1),s(2),&mut h);let x=x.map(|a|{let f=omit_server_announce_attributes(&a,s(2));json!([a,f])});json!([r(x),h])}
 "srtp"=>{let mut b=s(1).to_owned();match take_rtsp_response(&mut b,1){Ok(Some(x))=>json!(advertised_srtp_profile(&x,s(2))),_=>json!("bad")}}
 "response"=>{let mut b=s(1).to_owned();let x=take_rtsp_response(&mut b,c[2].as_u64().unwrap());let x=x.map(|p|p.map(|p|{let ok=ensure_rtsp_ok("STEP",&p);json!([p.status,p.status_text,p.body,header_value(&p,"Session"),r(ok)])}));json!([r(x),b])}
 "url"=>r(rtsp_endpoint_urls(s(1))),
 "announce"=>{let p:Value=serde_json::from_str(s(1)).unwrap();let st:Value=serde_json::from_str(s(2)).unwrap();let mut x=serde_json::Map::new();if !p.is_null(){x.insert("negotiatedStreamProfile".into(),p);}
   let ctx=SessionContext{session:crate::Session{session_id:String::new(),extra:x},settings:st};let f=c[3].as_u64().unwrap();let b=|n:u32|f>>n&1==1;
   json!(build_announce(&ctx,AnnounceParams{stream:MediaStreamConfig{color_quality:crate::Q(b(0),b(1)),hdr:b(2),..Default::default()},key:"KEY",key_id:4294967295,port:49006,address:"192.0.2.10",ufrag:"uf",password:"pw",fingerprint:"AA:BB",video_port:5004,video_packet_size:1216,rtcp_on_sctp:b(3),microphone_available:b(4),qos_timings_v5:b(5),unified_socket:b(6)}))}
 _=>crate::session::run(c)}}
