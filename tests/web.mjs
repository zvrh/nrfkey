import {getEventListeners} from "node:events"
import assert from "node:assert/strict"
import {readFileSync} from "node:fs"
import {createHash} from "node:crypto"
import {verify,plan,transfer,confirmChange,status,equal} from "../web/protocol.mjs"

const read = name=>new Uint8Array(readFileSync("target/test-data/"+name))
const blob=Buffer.from(new TextDecoder().decode(read("images/dev.pub")).split(" ")[1],"base64")
const key=blob.subarray(-97)
const receipt=new Uint8Array(16).fill(5)
class Hid extends EventTarget {
  vendorId=0xcafe
  productId=0x5284
  collections=[{usagePage:0xff00,usage:1}]
  async open() { this.opened=true }
  async close() { this.opened=false }
  async sendReport(id,p) {
    assert.equal(id,0)
    assert.equal(p.length,64)
    const data=new DataView(new ArrayBuffer(64))
    const bytes=new Uint8Array(data.buffer)
    if (this.payload) {
      const offset=new DataView(p.buffer).getUint32(4,true)
      assert.equal(offset,this.offset)
      if (p[0]===1) {
        assert(p[1]>0 && p[1]<=56 && p[1]%4===0)
        this.offset+=p[1]
        assert(offset>=512 || this.offset<=512)
        assert(equal(p.slice(8,8+p[1]),this.payload.slice(offset,this.offset)))
      } else {
        assert.equal(p[0],2)
        assert.equal(this.offset,this.payload.length)
        this.done=true
      }
      data.setUint32(4,this.offset+(this.badAck ? 1 : 0),true)
    } else {
      bytes.set(p.slice(0,2))
      const replies={
        0:new Uint8Array([this.finished?8:7,0,0,0,this.updated?2:1,0,0,0,this.updated?2:1,0,0,0,this.finished?2:1,0,0,0,this.updated&&!this.finished?8:0,0,0,0,this.locked?1:0,this.finished?1:0]),
        1:(this.key??key).slice(0,49),2:(this.key??key).slice(49),3:[],16:receipt,
      }
      if(this.state) replies[0]=this.state
      if(p[0]===16) {
        assert(equal(p.slice(3,51),this.approved))
        this.authorized=true
      }
      if(p[0]===17 || p[0]===18) {
        assert.deepEqual([...p.slice(2,6)],[3,83,87,68])
        this.lockOps.push(p[0])
        if(this.basic && p[0]===17) bytes[2]=0x2b
        else this.locked=true
        replies[p[0]]=this.locked ? receipt : []
      }
      const reply=replies[p[0]]
      if(p[0]===3 && !equal(p.slice(3,3+p[2]),receipt)) bytes[2]=39
      bytes[3]=reply.length
      bytes.set(reply,4)
    }
    this.dispatchEvent(Object.assign(new Event("inputreport"),{data,reportId:0}))
  }
}
const dev=new Hid()
const info=await status(dev)
assert.equal(info.fingerprint,"SHA256:"+createHash("sha256").update(blob).digest("base64").replace(/=+$/,""))
await confirmChange(dev,info,receipt)
await assert.rejects(confirmChange(dev,info,new Uint8Array(16)))
await assert.rejects(confirmChange(dev,info,new Uint8Array(16).fill(1)))
await assert.rejects(confirmChange(dev,{...info,slot:1},receipt))
await assert.rejects(confirmChange(dev,{...info,key:[]},receipt))
for(const [file,boot,app] of [["boot-only.zip",true,false],["app-only.zip",false,true],["update.zip",true,true]]) {
  assert.deepEqual(plan(await verify(read(file),info),info),{boot,app})
}
const data=read("update.zip")
for(const [slot,target] of [[0,"test2.img"],[1,"test-same.img"],[0,"update.boot"]]) {
  const bundle=await verify(data,{...info,slot})
  const result=target==="update.boot"?bundle.bootUpdate:bundle.appUpdate
  assert(equal(result.image,read(target)))
  for(const i of [0,8,32,80,175,511,512,data.length-1]) {
    const bad=data.slice()
    bad[i]^=1
    await assert.rejects(verify(bad,info))
  }
  await assert.rejects(verify(data,{...info,security:3}))
  await assert.rejects(verify(data,{...info,boot:8}))
  const dfu=Object.assign(new Hid(),{payload:result.image,offset:0,badAck:true})
  await assert.rejects(transfer(dfu,result.image,()=>{}))
  dfu.offset=0
  dfu.badAck=false
  await transfer(dfu,result.image,()=>{})
  assert(dfu.done)
}
console.log("WebHID status, signed APP/BOOT packages, transfer and receipt checks passed")

// Exercise the actual page handlers across both USB personalities.
const elements={}
const shown=[]
function element() {
  return {
    classList:{toggle(){}},
    append(...children){this.children=children},
    replaceChildren(...children){this.children=children},
    focus(){},click(){return this.onclick()},
    showModal(){assert(!this.open);this.open=true},
    close(){this.open=false}
  }
}
globalThis.document={createElement:element,getElementById:id=>elements[id]??=element()}
const flow=document.getElementById("flow")
const stepLights=document.getElementById("stepLights")
stepLights.replaceChildren=function(...children){
  this.children=children
  shown.push([elements.stepTitle.textContent,...children.map(row=>row.children[0].textContent)])
}
const boot=read("update.boot")
const bundle=await verify(data,info)
dev.approved=bundle.bootUpdate.id
const dfu=Object.assign(new Hid(),{productId:0x5285,payload:boot,offset:0})
const hid=Object.assign(new EventTarget(),{
  async requestDevice(){return [dev]},
  async getDevices(){
    if(dfu.done) {dev.updated=true;dev.finished=dfu.payload!==boot}
    return dev.authorized && !dfu.done ? [dfu] : [dev]
  },
})
Object.defineProperty(globalThis,"navigator",{value:{hid},configurable:true})
await import("../web/app.mjs")
assert.equal(elements.swdWarning.hidden,true)
assert(elements.legend.children.some(row=>row.className==="cue cyan"))
// Reload during DFU: wait for its idle reset without sending any report.
const {requestDevice,getDevices}=hid
let polls=0
hid.requestDevice=async({filters})=>{
  assert.deepEqual(filters.map(f=>f.productId),[dev.productId,dfu.productId])
  return [dfu]
}
hid.getDevices=async()=>++polls===1 ? [dfu] : [dev]
await elements.connect.onclick()
assert.match(elements.message.textContent,/已退出烧录模式/)
assert.equal(dfu.offset,0)
assert(!dfu.opened && !dev.authorized && dev.opened)
assert(elements.updateBoot.disabled && elements.updateApp.disabled)
Object.assign(hid,{requestDevice,getDevices})
dev.locked=true
await elements.connect.onclick()
assert.equal(elements.swdWarning.hidden,true)
dev.locked=false
await elements.connect.onclick()
assert.equal(elements.swdWarning.hidden,false)
assert.equal(elements.file.disabled,false)
const other=await crypto.subtle.generateKey({name:"ECDSA",namedCurve:"P-384"},false,["sign","verify"])
dev.key=new Uint8Array(await crypto.subtle.exportKey("raw",other.publicKey))
await elements.connect.onclick()
elements.file.files=[{name:"test.zip",size:data.length,arrayBuffer:async()=>data.buffer}]
await elements.file.onchange()
assert.match(elements.message.textContent,/发布密钥不匹配/)
assert(elements.updateBoot.disabled && elements.updateApp.disabled && !dev.authorized)
delete dev.key
await elements.connect.onclick()
assert.doesNotMatch(elements.message.textContent,/核对|指纹/)
elements.file.files=[{name:"test.zip",size:data.length,arrayBuffer:async()=>data.buffer}]
await elements.file.onchange()
assert.match(elements.target.textContent,/安全修复版本 2/)
assert.equal(elements.updateBoot.disabled,false)
assert(flow.open)
assert.equal(elements.stepAction.textContent,"更新 BOOT")
const prompts=[]
let answers=["cancel"]
const dialog=document.getElementById("confirmation")
dialog.showModal=()=>{
  assert.equal(dialog.returnValue,"cancel")
  prompts.push(elements.dialogBody.textContent)
  const answer=answers.shift()
  assert(answer)
  if(answer!=="escape") dialog.returnValue=answer
  queueMicrotask(()=>dialog.onclose())
}
await elements.stepAction.onclick()
assert(!flow.open)
assert(!dev.authorized)
assert.doesNotMatch(elements.dialogBody.textContent,/核对|指纹/)
assert.match(elements.dialogNote.textContent,/BOOT/)
answers=["accept","accept"]
await elements.updateBoot.onclick()
assert(dfu.done && dev.updated)
assert(shown.some(([title,...lights])=>title.includes("按住") && lights.includes("紫灯常亮") && lights.includes("绿灯亮起")))
assert(shown.some(([title,...lights])=>title.includes("校验固件") && lights.includes("白灯亮起")))
assert.equal(elements.percent.textContent,"100%")
assert(flow.open)
assert.equal(elements.stepAction.textContent,"更新 APP")
assert.equal(elements.updateApp.disabled,false)
assert.equal(elements.updateBoot.disabled,true)
assert.equal(elements.version.textContent,"0.0.7")
assert.match(elements.message.textContent,/更新成功/)
dev.approved=bundle.appUpdate.id
dev.authorized=false
Object.assign(dfu,{done:false,offset:0,payload:bundle.appUpdate.image})
// The APP is visible in the chooser before getDevices() reports it.
let choicesMade=0, autoPolls=0
hid.getDevices=async()=>{
  if(!dfu.done) return getDevices()
  autoPolls++
  return []
}
hid.requestDevice=async({filters})=>{
  assert.deepEqual(filters,[{vendorId:0xcafe,productId:0x5284,usagePage:0xff00,usage:1}])
  choicesMade++
  if(choicesMade===1) return []
  const before=autoPolls
  hid.dispatchEvent(Object.assign(new Event("connect"),{device:dev}))
  assert.equal(autoPolls,before)
  dev.finished=true
  return [dev]
}
const appRun=elements.stepAction.onclick()
const deadline=Date.now()+2000
while(elements.stepAction.textContent!=="立即重连" && Date.now()<deadline)
  await new Promise(resolve=>setTimeout(resolve,10))
assert.equal(elements.stepAction.textContent,"立即重连")
assert(!elements.stepAction.hidden && flow.open)
const pollsBeforeCancel=autoPolls
await elements.stepAction.click()
assert(autoPolls>pollsBeforeCancel)
await Promise.all([elements.stepAction.click(),elements.stepAction.click()])
await appRun
assert.equal(choicesMade,2)
assert.equal(getEventListeners(hid,"connect").length,0)
Object.assign(hid,{requestDevice,getDevices})
assert.equal(elements.dialogNote.hidden,true)
assert.doesNotMatch(elements.dialogBody.textContent,/核对|指纹|无法安装/)
assert.equal(elements.version.textContent,"0.0.8")
assert.equal(elements.updateApp.disabled,true)
assert.match(elements.message.textContent,/更新完成/)
assert(flow.open)
elements.stepClose.onclick()
assert(!flow.open)
console.log("Web console ZIP selection, cancellation, BOOT then APP and restart passed")
for(const [basic,choices,ops] of [
  [true,[false],[]],[true,[true,false],[17]],[true,[true,true],[17,18]],[false,[true],[17]]
]) {
  Object.assign(dev,{basic,locked:false,lockOps:[]})
  await elements.connect.onclick()
  prompts.length=0
  answers=choices.map(value=>value?"accept":"escape")
  await elements.lock.onclick()
  assert.equal(prompts.length,choices.length)
  if(prompts.length===2) assert.match(prompts[1],/基础 SWD 保护/)
  assert.deepEqual(dev.lockOps,ops)
  assert.equal(elements.swdWarning.hidden,choices.every(Boolean))
  if(flow.open) elements.stepClose.onclick()
}
console.log("SWD basic and enhanced confirmation flows passed")

// A receiver with cyan DFU lights requires the user to select it on first use.
dev.state=new Uint8Array([8,0,0,0,2,0,0,0,4,0,0,0,2,0,0,0,0,0,0,0,0,0])
dev.authorized=false
const cyanZip=read("cyan.zip")
const cyanBundle=await verify(cyanZip,await status(dev))
dev.approved=cyanBundle.appUpdate.id
Object.assign(dfu,{done:false,offset:0,payload:cyanBundle.appUpdate.image})
let notified=false
hid.getDevices=async()=>{
  if (dfu.done) {
    if(!notified) {
      assert.equal(getEventListeners(hid,"connect").length,1)
      notified=true
      hid.dispatchEvent(Object.assign(new Event("connect"),{device:dev}))
      return []
    }
    dev.state[0]=9
    dev.state[12]=3
    dev.state[21]=1
    return [dev]
  }
  return dev.authorized ? [] : [dev]
}
hid.requestDevice=async({filters})=>filters.length===1 ? [dfu] : [dev]
await elements.connect.onclick()
elements.file.files=[{name:"cyan.zip",size:cyanZip.length,arrayBuffer:async()=>cyanZip.buffer}]
await elements.file.onchange()
answers=["accept"]
shown.length=0
const running=elements.stepAction.onclick()
const until=Date.now()+6000
while(elements.stepAction.textContent!=="连接 NrfKey DFU" && Date.now()<until)
  await new Promise(resolve=>setTimeout(resolve,50))
assert(flow.open && !elements.stepAction.hidden)
assert.equal(elements.stepAction.textContent,"连接 NrfKey DFU")
assert(shown.at(-1).includes("青灯闪烁"))
elements.stepAction.click()
await running
assert(notified)
assert.equal(getEventListeners(hid,"connect").length,0)
assert(shown.some(([title,...lights])=>title.includes("写入") && lights.includes("青灯常亮")))
assert.match(elements.stepTitle.textContent,/更新完成/)
console.log("DFU selection dialog, cyan transfer and restart passed")
