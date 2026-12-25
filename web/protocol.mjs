const encoder = new TextEncoder()
export const equal = (a,b) => a.length === b.length && a.every((v,i)=>v===b[i])
const view = b => new DataView(b.buffer,b.byteOffset,b.byteLength)
const word = (b,i) => view(b).getUint32(i,true)
export const hash = async b => new Uint8Array(await crypto.subtle.digest("SHA-384", b))
function check(ok, reason="固件格式或地址错误") {
  if (!ok) throw new Error(reason)
}

import {inflateSync} from "./fflate.mjs"

export function versionText(n) {
  return [n>>>24,(n>>>16)&255,n&65535].join(".")
}

const images=[["app-a.bin",0x20000],["app-b.bin",0x60000],["boot.bin",0x9000]]
const limits=new Map([["manifest.json",4096],["manifest.sig",96],
  ["app-a.bin",261632],["app-b.bin",261632],["boot.bin",77312]])

function crc32(bytes) {
  let crc=-1
  for(const b of bytes) {
    crc^=b
    for(let i=0;i<8;i++) crc=(crc>>>1)^((crc&1)?0xedb88320:0)
  }
  return (~crc)>>>0
}

// Accept only the five flat, unencrypted DEFLATE entries produced by the signer.
function unpack(bytes) {
  const end=bytes.length-22
  const u16=i=>view(bytes).getUint16(i,true)
  const u32=i=>word(bytes,i)
  check(end>0 && bytes.length<=620000 && u32(end)===0x06054b50 && !u16(end+20)
    && u32(end+4)===0 && u16(end+8)===5 && u16(end+10)===5,"ZIP 目录无效")
  const start=u32(end+16)
  check(start+u32(end+12)===end)
  const files=new Map()
  let pos=start,local=0
  for(let i=0;i<5;i++) {
    check(u32(pos)===0x02014b50 && u32(pos+42)===local && u32(local)===0x04034b50)
    const nameLen=u16(pos+28), n=u32(pos+24), size=u32(pos+20)
    const name=new TextDecoder("utf-8",{fatal:true}).decode(bytes.slice(pos+46,pos+46+nameLen))
    check(limits.has(name) && !files.has(name) && n>0 && n<=limits.get(name),"ZIP 文件名、数量或大小异常")
    check(!u16(pos+8) && u16(pos+10)===8 && !u16(pos+30) && !u16(pos+32)
      && !u16(local+28) && u16(local+26)===nameLen
      && equal(bytes.slice(pos+8,pos+28),bytes.slice(local+6,local+26))
      && equal(bytes.slice(local+30,local+30+nameLen),encoder.encode(name)))
    const offset=local+30+nameLen
    local=offset+size
    check(local<=start)
    const body=inflateSync(bytes.subarray(offset,local),{out:new Uint8Array(n+1)})
    check(body.length===n && crc32(body)===u32(pos+16),"ZIP 数据损坏")
    files.set(name,body)
    pos+=46+nameLen
  }
  check(pos===end && local===start)
  return files
}

export async function verify(bytes,device) {
  const files=unpack(bytes)
  const meta=JSON.parse(new TextDecoder("utf-8",{fatal:true}).decode(files.get("manifest.json")))
  const sig=files.get("manifest.sig")
  check(meta.format===1 && meta.device==="nrfkey" && meta.chip==="nrf52840" && sig.length===96)
  const [major,minor,patch]=meta.version.split(".").map(Number)
  const version=major*16777216+minor*65536+patch
  const {app_version:app,boot_version:boot,security_version:security}=meta
  check(versionText(version)===meta.version && [version,app,boot,security].every(x=>Number.isInteger(x)&&x>0&&x<=0xffffffff))
  const header=new Uint8Array(512)
  const put=(offset,v)=>view(header).setUint32(offset,v,true)
  header.set(encoder.encode("NRFKZIP1"))
  put(8,version)
  put(12,security)
  header.set(encoder.encode("NRFK5284"),16)
  for(const [i,[name,base]] of images.entries()) {
    const body=files.get(name), entry=meta.images[name]
    const digest=await hash(body)
    check(entry.address===base && entry.size===body.length && body.length>=8 && body.length%4===0 &&
      entry.sha384===Array.from(digest,x=>x.toString(16).padStart(2,"0")).join(""),"镜像校验失败")
    const sp=word(body,0), pc=word(body,4)
    check(sp>=0x20000008 && sp<=0x2003ff00 && sp%8===0 && pc%2 && pc>=base+512 && pc<base+512+body.length)
    const offset=24+i*56
    put(offset,base)
    put(offset+4,body.length)
    header.set(digest,offset+8)
  }
  put(192,app)
  put(196,boot)
  const key=await crypto.subtle.importKey("raw",device.key,{name:"ECDSA",namedCurve:"P-384"},false,["verify"])
  check(await crypto.subtle.verify({name:"ECDSA",hash:"SHA-384"},key,sig,header.slice(0,200)),
    "更新包与设备的发布密钥不匹配，或固件签名无效。")
  header.set(sig,200)
  check(security>=device.security && version>=Math.max(device.version,device.pending)
    && app>=device.app && boot>=device.boot,"禁止降低发布版本、组件版本或安全修复版本")
  check(version>device.version || (boot===device.boot && app===device.app && security===device.security),"发布版本冲突")
  check(!device.pending || (version===device.pending && boot===device.boot && app>device.app) ||
    (version>device.pending && boot>device.boot),"请先选择未完成更新的 ZIP")
  const updates=[]
  for(const [name,index] of [["BOOT",2],["APP",1-device.slot]]) {
    const [file,base]=images[index]
    const body=files.get(file)
    put(296,base)
    const image=new Uint8Array(512+body.length)
    image.set(header)
    image.set(body,512)
    updates.push({name,image,id:await hash(header)})
  }
  return {version,boot,app,security,bootUpdate:updates[0],appUpdate:updates[1]}
}

// If only release metadata changes, commit the signed header through the APP trial.
export function plan(bundle,device) {
  const boot=bundle.boot>device.boot
  const app=bundle.app>device.app || (!boot && bundle.version>device.version)
  return {boot,app}
}

export function exchange(dev, report, timeout=5000) {
  return new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>finish(reject,new Error("设备响应超时，请重新连接")),timeout)
    function finish(callback,value) {
      clearTimeout(timer)
      dev.removeEventListener("inputreport",read)
      callback(value)
    }
    function read({data,reportId}) {
      if (reportId!==0 || data.byteLength!==64) return finish(reject,new Error("HID 报文异常"))
      finish(resolve,new Uint8Array(data.buffer,data.byteOffset,64))
    }
    dev.addEventListener("inputreport",read)
    dev.sendReport(0,report).catch(e=>finish(reject,e))
  })
}

let sequence=0
export async function command(dev,op,body=[]) {
  const packet=new Uint8Array(64)
  packet.set([op,++sequence & 255,body.length,...body])
  const r=await exchange(dev,packet,op>=16 ? 26000 : 5000)
  check(r[0]===op && r[1]===packet[1] && r[3]<=60,"维护响应异常")
  if(op===0x11 && r[2]===0x2b && r[3]===0) return null
  check(!r[2],"设备拒绝请求或授权超时，请重新发起操作。")
  return r.slice(4,4+r[3])
}

export async function status(dev) {
  const r=await command(dev,0)
  const key=new Uint8Array([...await command(dev,1),...await command(dev,2)])
  check(r.length===22 && r[20]<=1 && r[21]<=1 && key.length===97 && key[0]===4,"设备信息异常")
  const blob=[]
  for(const field of [encoder.encode("ecdsa-sha2-nistp384"),encoder.encode("nistp384"),key])
    blob.push(0,0,0,field.length,...field)
  const digest=await crypto.subtle.digest("SHA-256",new Uint8Array(blob))
  const fingerprint="SHA256:"+btoa(String.fromCharCode(...new Uint8Array(digest))).replace(/=+$/,"")
  return {version:word(r,0),security:word(r,4),boot:word(r,8),app:word(r,12),pending:word(r,16),
    locked:r[20],slot:r[21],key,fingerprint}
}

export async function transfer(dev,image,progress) {
  async function send(off,n) {
    const packet=new Uint8Array(64)
    packet.set([n ? 1 : 2,n])
    view(packet).setUint32(4,off,true)
    packet.set(image.subarray(off,off+n),8)
    const ack=await exchange(dev,packet)
    check(!ack[0] && word(ack,4)===off+n,"写入失败，偏移量 "+off)
  }
  for (const [start,end] of [[0,512],[512,image.length]]) {
    for(let off=start;off<end;off+=56) {
      const n=Math.min(56,end-off)
      await send(off,n)
      progress((off+n)/image.length)
    }
  }
  await send(image.length,0)
}

export async function confirmChange(dev,expected,receipt) {
  const actual=await status(dev)
  check(equal(actual.key,expected.key) &&
    ["slot","version","security","boot","app","pending","locked"].every(k=>actual[k]===expected[k]),
    "重启后设备信息不符，请检查是否已回滚")
  check(receipt.length===16 && receipt.some(Boolean) && !(await command(dev,3,receipt)).length,"设备回执无效")
  return actual
}
