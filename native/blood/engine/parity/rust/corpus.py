import json,random,re,sys
R=random.Random(494); src=open(sys.argv[1]).read()+open(sys.argv[2]).read()
names=sorted(set(re.findall(r'(?:video|vqos)\[0\]\.[\w.]+|(?:general|packetPacing|runtime|ri|mic|bwe)\.[\w.]+',src)))
names=[n for n in names if not n.endswith('.')]
vals=["0","1","2","3","5","8","10","20","40","49","50","100","101","255","256","1000","12135","75000","4294967295","4294967296","-1","+1","01"," 7 ","","auto","1.5","64","0x10","\u00a064\u00a0","\u000b1","é","99999999999999999999","A"*20,"[::1]","a:b"]
seps=["\r\n"]*8+["\n","\r","\r\n\r\n","\n\n"]
def attr(n=None,v=None):
    n=n or R.choice(names); v=R.choice(vals) if v is None else v
    if R.random()<.1: n=n.upper() if R.random()<.5 else n.lower()
    return R.choice(["a=x-nv-"]*7+["a=","A=X-NV-","x-nv-"," a=x-nv-","a=X-NV-"])+n+R.choice([":"]*9+["=",""," : "])+v
qosn=["nv-video-qos-feedback-version","nv-video-qos-timings-version","nv-video-qos-blob-stats-version"]
def qv(): return R.choice(["7","5","9","8","99","0","255","256","+7","","7x"," 9 ","-1"])
def extra():
    return R.choice([lambda:"m="+R.choice(["video","VIDEO","audio","application","x",""])+" "+R.choice(["5004","0","65536","x",""])+" RTP/SAVPF "+R.choice(["96 97","96","","111"]),
     lambda:"a=control:"+R.choice(["streamid=video/0","streamid=video/0/0","*","","rtsps://h/x","RTSP://H","StreamID=Video/1","trackID=1"]),
     lambda:"a="+R.choice(qosn)+R.choice([":","=",""])+qv(),
     lambda:"a=fmtp:"+R.choice(["96","97","111"])+R.choice([" ","\t","\u2003","  "])+";".join(R.choice(qosn+["packetization-mode"])+"="+qv() for _ in range(R.randint(0,4))),
     lambda:"c=IN IP4 1.2.3.4",lambda:"t=0 0",lambda:"v=0",lambda:"k=HMAC:00",lambda:"",
     lambda:attr("video[0].videoSplitEncodeStripsPerFrame"),lambda:attr("general.maxQosMessagesSize",R.choice(["106","105","1071","4000","x","","+9","212"])),
     lambda:attr("vqos[0].drc.upperQpThreshold"),lambda:attr("video[0].framePacing.feedbackMode"),
     lambda:attr("general.iceUsernameFragment",R.choice(["ab12","ff","a b","é","a:b","x"*253])),lambda:attr("general.serverBundlePort",R.choice(["47998","0","65536","+5"])),
     lambda:attr("runtime.encryptionKey",R.choice(["ab"*32,"AB"*32,"zz"*32,"ab"])),lambda:attr("runtime.encryptionKeyId",R.choice(["7","-7","4294967299","x"]))])()
def sdp(n=None):
    out=""
    for _ in range(R.randint(0,25) if n is None else n):
        out+=(attr() if R.random()<.55 else extra())+R.choice(seps)
        if R.random()<.07: out+=R.choice([";;","||",";;v=0\r\n","||v=0\r\n"])
    return out
hdroffer="".join("a=x-nv-video[0].%s:0\r\n"%k for k in ["contextType","surfaceFormat","dx9EnableNv12","dx9EnableHdr"])
def announce_args():
    prof=R.choice([None,{},{"codec":R.choice(["av1","H265","hevc","H264",5]),"fps":R.choice([120,10,600,60.0,-1,"60"]),"resolution":R.choice(["3840x2160","2560X1440","x","1920","+1x2",7])},{"codec":"H265","fps":120,"resolution":"3840x2160","dynamicStreamingMode":R.choice([0,3,4,260,-1,None])}])
    st=R.choice([{}, {"maxBitrateMbps":R.choice([0,0.22,0.2235,75.0005,150,200,900,1e400 if 0 else 1e300,"9",-3,33.3335]),"codec":"av1","fps":R.choice([30,90,100,99]),"resolution":"3440x1440","saveBandwidth":R.choice([True,False,1])}])
    return [json.dumps(prof),json.dumps(st),R.randint(0,127)]
def resp():
    b=R.choice(["","\r\n\r\n","\n"])+R.choice(["RTSP/1.0 "]*6+["RTSP/1.0","","RTSP/1.0  "])+R.choice(["200 OK","455 Bad State","503 X","403 F","401","200","abc","99999 X","2é0 X","\x01\"\\ \u2028é"])+R.choice(["\r\n","\n"])
    for _ in range(R.randint(0,5)):
        b+=R.choice(["CSeq: 1","cseq:2","CSeq: x","Request-Id: 1","Request-Id: 2","Content-Length: 4","content-length: 0","Content-Length: x","Content-Length: 4194304","Content-Length: 18446744073709551615","Session: abc;timeout=1","Session :  z ","nocolon","X-Srtp: AEAD_AES_256_GCM","Transport: a;crypto=aes_cm_128_hmac_sha1_80","é: ü","Content-Length:\u00a04"])+R.choice(["\r\n"]*4+["\n"])
    return b+R.choice(["\r\n","\n",""])+R.choice(["","test","testmore","é","éabc","\r\nRTSP"])
def url():
    return R.choice(["rtsps://"]*9+["rtsp://","https://","RTSPS://",""])+R.choice(["","u@","a:b@","%41@","@"] if R.random()<.2 else [""])+R.choice(["seat.nvidiagrid.net","1.2.3.4","[::1]","[::ffff:8.8.8.8]","[1.2.3.4]","[::1%25eth]","[[::1]]","","é.com","a b","a_b","a%b","[::1]x","a[::1]","a\\b","a|b","h~","[1:2:3:4:5:6:7:8]","[1:2:3:4:5:6:7:8:9]","[::1"])+R.choice([":322",":0",":65535",":65536",":",":x","",":+5",":1:2",":0322"])+R.choice(["","/","/session","/a b","/é","?q","?a\"b","/\"{}`","/`","?`","#f","/x#f","/\x7f","/<","/\x01","/\\^","*","/\u0085"])
out=[]
for _ in range(6000):
    d=sdp()
    out+= [["attr",d,R.choice(names)],["control",d],["shape",d],["size",d],["natt",d],["key",d],["qos",d]]
for _ in range(9000):
    a=json.loads(json.dumps(announce_args())); out.append(["announce"]+a)
    out.append(["response",resp(),R.choice([1,1,1,2])]); out.append(["srtp","RTSP/1.0 200 OK\r\nCSeq: 1\r\n"+R.choice(["","Transport: x;AEAD_AES_128_GCM_8;y\r\n","X-Crypto: aead_aes_256_gcm_8x AES_CM_256_HMAC_SHA1_32\r\n"])+"\r\n",R.choice(["","a=crypto:1 AES_CM_128_HMAC_SHA1_80 x\r\n","foo\nAEAD_AES_128_GCM_8 AEAD_AES_256_GCM"])]); out.append(["url",url()])
    out.append(["hid",R.choice(["0x","0X1f","ff","12","fg","-1","+5","0xg"," 7 ","4294967295","4294967296","é","e","1e","99999999999999999999","0x+5"])])
    out.append(["hex","".join(R.choice("0129afFAg") for _ in range(R.randint(0,6)))])
    out.append(["ufrag",R.choice([None,"PING","ping","00ff","xyz",""]),R.choice([None,"d"]),R.choice([None,"b"]),R.choice([5,6])])
    out.append(["candidates",R.choice(["streamid=video/0","streamid=video/0/0","StreamID=Video/1","/x","//x","rtsps://h/x","","é"]),R.choice(["rtsps://h:322","rtsps://h:322//"])])
    out.append(["peer",R.choice([";",",","; "]).join(R.choice(["unicast","source=1.2.3.4","SOURCE = x","X-GS-ServerPort=5004-5005","x-gs-serverport=5004","X-GS-ServerPort=0","X-GS-ServerPort=5004-","X-GS-ServerPort=+5-9","X-GS-ServerPort= 5004 - 5005","source=","X-GS-ServerPort"]) for _ in range(R.randint(0,5)))])
def pick(lines,n):
    out=""
    for _ in range(n):
        out+=R.choice(lines)()+R.choice(["\r\n"]*9+["\n"])
        if R.random()<.06: out+=R.choice([";;","||"])
    return out
M=lambda:"m="+R.choice(["video","video","Video","audio"])+" "+R.choice(["5004","x","0"])+" RTP/SAVPF "+R.choice(["96 97","96","\u00a096"])
C=lambda:"a=control:"+R.choice(["streamid=video/0","*","","rtsps://h/x","RTSP://H","StreamID=V/1","trackID=1"])
Q=lambda:R.choice(["a=","a= ",""])+R.choice(qosn+[qosn[0].upper()])+R.choice([":","="," : "])+R.choice(["7","5","9","10","9","255","256","07","x",""])
F=lambda:"a=fmtp:"+R.choice(["96","96","97","98"])+R.choice([" ","\t","\u2003"])+";".join(R.choice(qosn)+"="+R.choice(["7","5","9","9","12"]) for _ in range(R.randint(1,3)))
U=lambda:R.choice(["a=x-nv-","a=","A=X-nv-"])+R.choice(["general.iceUsernameFragment","general.iceUserNameFragmentV2"])+":"+R.choice(["ab12","ff","a b","é","a:b","x"*251,"x"*252])
P=lambda:"a=x-nv-general.serverBundlePort:"+R.choice(["47998","0","65536","+5","1"])
K=lambda:"a=x-nv-runtime.encryptionKey:"+R.choice(["ab"*32,"Ab"*32,"zz"*32,"ab"])
I=lambda:"a=x-nv-runtime.encryptionKeyId:"+R.choice(["7","-7","4294967299","x","9223372036854775808"])
for _ in range(8000):
    out.append(["control",pick([M,C],R.randint(1,6))]);out.append(["shape",pick([M,C,lambda:"c=x"],R.randint(1,8))])
    q=M()+"\r\n"+pick([Q,F,F],R.randint(1,3))+R.choice(["",M()+"\r\n"+Q()+"\r\n","a=x-nv-video[0].framePacing.feedbackMode:"+R.choice("012")+"\r\n"]);out.append(["qos",q])
    out.append(["natt",pick([U,P],R.randint(2,5))]);out.append(["key",pick([K,I],R.randint(2,4))])
    n=R.choice(names);out.append(["attr",pick([lambda:attr(n)],R.randint(1,5)),n])
    out.append(["url","rtsps://"+R.choice(["h.example","[::1]","1.2.3.4","[2001:db8::1]"])+R.choice(["",":322",":1",":65535",":0"])+R.choice(["","/","/a?b=\"","/a?b=`","/a`","/a?b","/~{}","?x","/é"])])
    out.append(["response","RTSP/1.0 "+R.choice(["200 OK","503 Busy","403 No","455 Bad State"])+"\r\nCSeq: 1\r\nSession: "+R.choice(["a;t=1","b"])+"\r\nContent-Length: "+str(R.randint(0,6))+"\r\n\r\n"+R.choice(["abcdef","ééé","abc"]),1])
base=[json.loads(l) for l in open(sys.argv[3])] if len(sys.argv)>3 else []
for a in base:
    for _ in range(4): out.append(["negotiate",a,sdp()+(hdroffer if R.random()<.5 else "")+R.choice(["",";;"+sdp()])])
for c in out: print(json.dumps(c,ensure_ascii=False))
