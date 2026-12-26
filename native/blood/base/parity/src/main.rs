use reqwest::blocking::{Client,RequestBuilder};
use std::error::Error;
fn show(label:&str, r: RequestBuilder){ 
  let out = match r.send(){ Ok(r)=>{let s=r.status().as_u16(); let u=r.url().to_string(); let l=r.content_length(); match r.text(){Ok(t)=>format!("{s} {u} {l:?} {t:?}"),Err(e)=>fail(e)}}, Err(e)=>fail(e)};
  println!("{label}: {out}");
}
fn fail(e:reqwest::Error)->String{ let e=e.without_url(); format!("{e} [{}]", stage(&e).unwrap_or("-")) }
fn stage(error:&reqwest::Error)->Option<&'static str>{
  if error.is_timeout(){return Some("timeout")}
  let mut source=error.source();
  while let Some(c)=source{ if c.to_string()=="dns error"{return Some("dns")} 
    if c.to_string().contains("certificate"){return Some("tls")}
    source=match c.downcast_ref::<std::io::Error>(){Some(io)=>io.get_ref().map(|i|i as _),None=>c.source()};}
  error.is_connect().then_some("connect")
}
fn main(){
  let base=std::env::args().nth(1).unwrap();
  if base=="system" {
    let c=Client::builder().timeout(std::time::Duration::from_secs(5)).build().unwrap();
    for u in ["http://proxied.test/a?b","https://proxied.test/","http://skipped.test/","http://10.1.2.3/"] { show(u, c.get(u)); }
    return
  }
  let c=Client::builder().no_proxy().timeout(std::time::Duration::from_secs(6)).build().unwrap();
  show("get", c.get(format!("{base}/a b/%7e?x=1 2&é")).query(&[("q","a b&c~*")]).header("X-A","1").header("x-a","2"));
  show("post-empty", c.post(format!("{base}/echo")));
  show("post-emptybody", c.post(format!("{base}/echo")).body(""));
  show("json", c.post(format!("{base}/echo")).json(&serde_json::json!({"a":1})).bearer_auth("t"));
  show("form", c.post(format!("{base}/echo")).form(&[("a","1 2"),("b","&~é")]));
  show("put", c.put(format!("{base}/echo")).basic_auth("u",Some("p")).body("x"));
  show("delete", c.delete(format!("{base}/echo")));
  show("ct", c.post(format!("{base}/echo")).header("content-type","text/plain").json(&1));
  show("userinfo", c.get(base.replace("http://","http://us%40:p%3A@")));
  for s in [301,302,303,307,308]{ 
    show(&format!("post{s}"), c.post(format!("{base}/r/{s}?z=1#frag")).body("abc").header("content-type","x/y").header("cookie","k"));
    show(&format!("put{s}"), c.put(format!("{base}/r/{s}")).body("abc"));
  }
  show("loop", c.get(format!("{base}/loop")));
  show("away", c.get(format!("{base}/away")).bearer_auth("t"));
  show("noloc", c.get(format!("{base}/noloc")));
  show("scheme", c.get(format!("{base}/scheme")));
  for k in ["chunked","close","short","chunkshort","badchunk","dupsame","dupdiff","tegzip","http10te","garbage","empty","status204","badlen","lf","fold","space","one00","slowbody","slowhead","neglen","pluslen","http2ver","nophrase","biglen","status099","teident","gzipchunk","chunkext","chunklf","nocolon","latin1"]{
    show(k, c.get(format!("{base}/raw/{k}")));
    // The server closes each of these connections; reqwest fails if it reuses one before it has noticed.
    std::thread::sleep(std::time::Duration::from_millis(20));
  }
  show("head", c.head(format!("{base}/raw/head")));
  show("scheme-in", c.get("ftp://a/")); show("bad", c.get("nonsense")); show("crlf", c.get(&base).header("a","b\r\nc")); show("hname", c.get(&base).header("a b","c"));
  show("refused", c.get("http://127.0.0.1:1/")); show("dns", c.get("http://does-not-exist.invalid/"));
  let p=Client::builder().proxy(reqwest::Proxy::all(base.replace("http://","http://us%40:p%3A@")).unwrap()).timeout(std::time::Duration::from_secs(2)).build().unwrap();
  show("proxy-http", p.get("http://origin.test/p?q").header("user-agent","ua")); show("proxy-https", p.get("https://origin.test/p").header("user-agent","ua"));
  show("proxy-v6", p.get("https://[::1]:99/p"));
  for k in WS_CASES { println!("ws-{k}: {}", talk(&format!("{}/ws/{k}?a=b", base.replace("http://","ws://")))); }
}
const WS_CASES:[&str;38]=["text","frag","ping","pingfrag","binary","len16","len64","close","closenone","closebad","closeone","closeutf8","masked","rsv","ctlfrag","ctlbig","badop","badctl","contfirst","newfrag","toobig","toobigfrag","utf8bad","utf8split","cut","end","afterclose","pong","empty","s403","s302","s200","noupgrade","badconn","badkey","noproto","wrongproto","early"];
fn talk(url:&str)->String{
  use tungstenite::{client::IntoClientRequest,protocol::WebSocketConfig,Message};
  let mut r=url.into_client_request().unwrap();
  r.headers_mut().insert("Origin","https://o.test".parse().unwrap());
  r.headers_mut().insert("X-A","1".parse().unwrap());
  r.headers_mut().insert("Sec-WebSocket-Protocol","p1, p2".parse().unwrap());
  let stream=std::net::TcpStream::connect(url.split('/').nth(2).unwrap()).unwrap();
  let config=WebSocketConfig::default().max_message_size(Some(80000)).max_frame_size(Some(80000));
  let mut s=match tungstenite::client::client_with_config(r,stream,Some(config)){Ok((s,_))=>s,Err(tungstenite::HandshakeError::Failure(e))=>return detail(&e),Err(_)=>unreachable!()};
  let mut out=Vec::new();
  if let Err(e)=s.send(Message::Text("hello".into())){return detail(&e)}
  loop{ match s.read(){
    Ok(Message::Text(t))=>out.push(format!("text {} {:?}",t.len(),&t[..t.len().min(9)])),
    Ok(Message::Binary(b))=>out.push(format!("binary {:?}",&b[..b.len().min(9)])),
    Ok(Message::Ping(b))=>out.push(format!("ping {:?}",&b[..])),
    Ok(Message::Pong(b))=>out.push(format!("pong {:?}",&b[..])),
    Ok(Message::Close(f))=>out.push(match f{Some(f)=>format!("close {} {:?}",u16::from(f.code),f.reason.as_str()),None=>"close none".into()}),
    Ok(_)=>{}, Err(e)=>{out.push(detail(&e));break} } }
  out.join(", ")
}
fn detail(e:&tungstenite::Error)->String{ use tungstenite::Error::*; match e {
  ConnectionClosed=>"connection-closed".into(), AlreadyClosed=>"already-closed".into(),
  Io(e)=>format!("io kind={:?} os_code={}",e.kind(),e.raw_os_error().map_or("none".into(),|c|c.to_string())),
  Capacity(_)=>"capacity".into(), Protocol(e)=>format!("protocol={}",format!("{e:?}").split(['(',' ','{']).next().unwrap()),
  Utf8(_)=>"utf8".into(), Http(r)=>format!("http status={}",r.status().as_u16()), _=>format!("{e:?}") } }
