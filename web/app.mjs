import {command,status,transfer,verify,confirmChange,plan,versionText} from "./protocol.mjs"

const $ = id=>document.getElementById(id)
const sleep = ms=>new Promise(done=>setTimeout(done,ms))
const filter = productId=>({vendorId:0xcafe,productId,usagePage:0xff00,usage:1})
const APP=0x5284, DFU=0x5285
let device, info, bundle, busy=false

function message(text,error=false) {
  $("message").textContent=text
  $("message").classList.toggle("error",error)
}
// The legend and all step dialogs share the same color and instruction text.
const cues={
  release:["purple","紫灯快闪","先松开触摸区"],
  ready:["purple","紫灯慢闪","开始长按 5 秒"],
  hold:["purple","紫灯常亮","正在计时，保持按住"],
  approved:["green","绿灯亮起","授权成功，立即松手"],
  waiting:["cyan","青灯闪烁","已进入烧录模式，等待连接"],
  writing:["cyan","青灯常亮","正在传输，请勿拔线"],
  verify:["white","白灯亮起","正在校验并提交固件"],
  restart:["green","绿灯短亮","设备启动，随后熄灯"],
  failed:["red","红灯短亮","操作失败或超时"],
  lock:["red","红灯快闪","锁定 SWD 时按住 8 秒"],
  initialDfu:["purple","紫灯闪烁","已进入烧录模式，无需触摸"],
  initialWrite:["purple","紫灯闪烁","正在传输，请勿拔线"]
}
function lights(id,keys) {
  $(id).replaceChildren(...keys.map(key=>{
    const [color,name,hint]=cues[key]
    const row=document.createElement("div")
    row.className="cue "+color
    const badge=document.createElement("span")
    badge.textContent=name
    row.append(badge,hint)
    return row
  }))
}
let cyan=true
const waiting=()=>cyan?"waiting":"initialDfu"
const writing=()=>cyan?"writing":"initialWrite"
function legend(boot) {
  // The currently installed receiver controls LEDs, including during its own upgrade.
  cyan=boot>=4
  lights("legend",["release","ready","hold","approved",waiting(),writing(),"verify","restart","failed","lock"])
}
legend(4)

const flow=$("flow")
function dismiss() {
  if(flow.open) flow.close()
  $("stepAction").onclick=null
  $("stepClose").onclick=null
  flow.oncancel=null
}
function step(label,title,body,keys,{done=false,error=false,button="",click=null,cancel=null,meter=false}={}) {
  message(body,error)
  $("stepLabel").textContent=label
  $("stepTitle").textContent=title
  $("stepBody").textContent=body
  lights("stepLights",keys)
  $("meter").hidden=!meter
  $("stepActions").hidden=!done && !button
  $("stepClose").textContent=done?"关闭":"取消"
  $("stepClose").onclick=cancel || dismiss
  $("stepAction").hidden=!button
  $("stepAction").textContent=button
  $("stepAction").onclick=click
  flow.classList.toggle("danger",error)
  flow.oncancel=e=>{
    e.preventDefault()
    if(cancel) cancel()
    else if(done) dismiss()
  }
  if(!flow.open) flow.showModal()
  if(button) $("stepAction").focus()
  else if(done) $("stepClose").focus()
}
function offerUpdate(title,body,keys,boot) {
  const id=boot?"updateBoot":"updateApp"
  step("固件更新",title,body,keys,{done:true,button:boot?"更新 BOOT":"更新 APP",click:()=>{
    dismiss()
    return $(id).click()
  }})
}
function touchStep() {
  step("步骤 1 / 4 · 触摸授权","请按住触摸区 5 秒",
    "先松手，等紫灯慢闪再按住。请在 20 秒内完成，提前松手需重新计时。",
    ["release","ready","hold","approved"])
}
function lockStep() {
  step("SWD 调试保护","请按住触摸区 8 秒","先松手，等红灯快闪后按住，绿灯亮起时松手。",["lock","approved"])
}

function render() {
  $("connect").disabled=busy || !navigator.hid
  $("connect").textContent=info ? "重新连接" : "连接设备"
  $("name").textContent=info ? "NrfKey · nRF52840" : "尚未连接"
  $("version").textContent=info ? versionText(info.version) : "—"
  $("security").textContent=info?.security ?? "—"
  $("slot").textContent=info ? "AB"[info.slot] : "—"
  $("swd").textContent=info ? (info.locked ? "已配置" : "未配置") : "—"
  const unprotected=info?.locked===0
  $("swd").classList.toggle("warning",unprotected)
  $("swdWarning").hidden=!unprotected
  $("key").textContent=info?.fingerprint ?? "—"
  $("file").disabled=busy || !info
  $("lock").disabled=busy || !info || !!info.locked
  const need=bundle && info ? plan(bundle,info) : {}
  $("updateBoot").disabled=busy || !need.boot
  $("updateApp").disabled=busy || !need.app || !!need.boot
  for(const id of ["boot","app"]) {
    $(id).textContent=!info ? "—" : "v"+info[id]+(!bundle ? "" :
      need[id] ? (bundle[id]===info[id] ? " · 提交发布信息" : " → v"+bundle[id]+" · 待更新") : " · 已是目标版本")
  }
  $("target").textContent=bundle ? "目标版本 "+versionText(bundle.version)+" · 安全修复版本 "+bundle.security :
    info?.pending ? "尚未完成 "+versionText(info.pending)+"，请选择对应 ZIP" : "文件将在本机校验"
}
function clearFile() {
  bundle=null
  $("file").value=""
  $("filename").textContent="选择 NrfKey 更新包 .zip"
}
function action(fn) {
  return async ()=>{
    if (busy) return
    busy=true
    render()
    try { await fn() }
    catch(e) {
      const text=e.message || String(e)
      if(flow.open) step("操作中断","请检查设备状态",text,["failed"],{done:true,error:true})
      else message(text,true)
    }
    finally {
      busy=false
      if (!device?.opened) info=null
      render()
    }
  }
}
async function choose(...pids) {
  const [dev]=await navigator.hid.requestDevice({filters:pids.map(filter)})
  if (!dev) throw new Error("未选择设备")
  return dev
}
async function waitForDfuExit() {
  // A page reload loses the approved image and receipt. Never resume writes
  // or open the receiver while it is waiting for its original host.
  const end=Date.now()+55000
  step("恢复连接","正在等待设备退出烧录模式","设备正在烧录模式。请保持连接，空闲约 45 秒后会自动退出。",[waiting()])
  while(Date.now()<end) {
    if(!await known(DFU)) return reconnect(APP)
    await sleep(500)
  }
  throw new Error("烧录模式尚未退出。请确认没有其他页面在传输，待设备重启后再连接。")
}
async function known(pid) {
  const list=(await navigator.hid.getDevices()).filter(d=>d.vendorId===0xcafe && d.productId===pid &&
    d.collections.some(c=>c.usagePage===0xff00 && c.usage===1))
  if (list.length>1) throw new Error("请只连接一把安全密钥")
  return list[0]
}
function reconnect(pid,label="设备重连",keys=["restart"]) {
  const isDfu=pid===DFU
  return new Promise((resolve,reject)=>{
    let settled=false, choosing=false, probing=false, poll, prompt
    const timeout=setTimeout(()=>finish(reject,new Error("等待设备超时，请重新连接并检查版本。")),isDfu?42000:90000)
    function finish(callback,value) {
      if(settled) return
      settled=true
      clearTimeout(timeout)
      clearTimeout(prompt)
      clearTimeout(poll)
      navigator.hid.removeEventListener("connect",connected)
      callback(value)
    }
    function connected(e) {
      if(e.device.vendorId===0xcafe && e.device.productId===pid) probe()
    }
    async function probe() {
      if(settled || choosing || probing) return
      clearTimeout(poll)
      probing=true
      try {
        const dev=await known(pid)
        if(dev && !choosing) finish(resolve,dev)
      } catch(e) {
        if(!choosing) finish(reject,e)
      } finally {
        probing=false
        if(!settled && !choosing) poll=setTimeout(probe,300)
      }
    }
    async function select() {
      if(settled || choosing) return
      choosing=true
      clearTimeout(poll)
      try {
        // Keep requestDevice in the click handler and pause automatic selection.
        const [dev]=await navigator.hid.requestDevice({filters:[filter(pid)]})
        if(dev) finish(resolve,dev)
      } catch(e) {
        if(e.name!=="NotFoundError" && e.name!=="AbortError") finish(reject,e)
      } finally {
        choosing=false
        if(!settled) probe()
      }
    }
    const cancel=()=>finish(reject,new Error(isDfu?"已取消连接。请等待设备退出烧录模式，再重新连接。":"已停止等待，尚未核对设备状态。请重新连接并检查版本。"))
    if(isDfu) {
      prompt=setTimeout(()=>step("步骤 2 / 4 · 连接烧录设备","请选择 NrfKey DFU",
        "点击下方按钮，在浏览器中选择 NrfKey DFU，再点击「连接」。无需再次触摸。",
        [waiting()],{button:"连接 NrfKey DFU",cancel,click:select}),3000)
    } else {
      step(label,"正在等待设备重启",
        "网页会自动重连。若绿灯已短亮并熄灭，仍在等待，可点击「立即重连」，在列表中选择 NrfKey。请勿拔线。",
        keys,
        {button:"立即重连",cancel,click:select})
      $("stepClose").textContent="停止等待"
    }
    navigator.hid.addEventListener("connect",connected)
    probe()
  })
}
function ask({title,body,note="",accept,danger=false,signals=[]}) {
  dismiss()
  lights("dialogLights",signals)
  const dialog=$("confirmation")
  $("dialogTitle").textContent=title
  $("dialogBody").textContent=body
  $("dialogNote").textContent=note
  $("dialogNote").hidden=!note
  $("dialogAccept").textContent=accept
  dialog.classList.toggle("danger",danger)
  // Escape must cancel even if the previous dialog was accepted.
  dialog.returnValue="cancel"
  return new Promise(resolve=>{
    dialog.onclose=()=>{
      dialog.onclose=null
      if(!info || !device?.opened) {
        message("设备已断开，请重新连接。",true)
        resolve(false)
      } else {
        resolve(dialog.returnValue==="accept")
      }
    }
    dialog.showModal()
  })
}

async function maintain(update) {
  const expected={...info}
  const timings={}
  let start=performance.now()
  function mark(stage) {
    const now=performance.now()
    timings[stage]=Math.round(now-start)
    start=now
  }
  if (update) {
    if(await known(DFU)) throw new Error("请先断开其他 DFU 设备")
    expected.security=bundle.security
    if (update.name==="BOOT") {
      expected.boot=bundle.boot
      if(bundle.app>info.app) expected.pending=bundle.version
      else Object.assign(expected,{version:bundle.version,pending:0})
    } else Object.assign(expected,{version:bundle.version,app:bundle.app,pending:0,slot:1-info.slot})
  } else expected.locked=1
  const approved=await ask(update ? {
    title:"确认更新 "+update.name,
    body:$("target").textContent,
    note:update.name==="BOOT" ? "BOOT 无试运行回滚，启动失败可能需要全片擦除。" : "",
    signals:["ready","approved"],
    accept:"更新 "+update.name,
    danger:update.name==="BOOT"
  } : {
    title:"确认锁定 SWD",
    body:"锁定后将限制通过调试接口访问设备。",
    note:"恢复调试需要全片擦除，所有凭据将永久丢失。",
    signals:["lock"],
    accept:"继续锁定",
    danger:true
  })
  if(!approved) return
  if(update) touchStep()
  else lockStep()
  const swd=[83,87,68]
  let receipt=await command(device,update ? 0x10 : 0x11,update ? update.id : swd)
  if(!update && receipt===null) {
    if(!await ask({
      title:"再次确认基础 SWD 保护",
      body:"当前芯片未识别为支持增强型保护的版本。基础 SWD 保护抵御物理攻击的能力有限。",
      note:"恢复调试仍需全片擦除。请在 60 秒内确认，随后按红灯提示长按 8 秒。",
      signals:["lock"],
      accept:"启用基础保护",
      danger:true
    })) {
      if(info) message("已取消，SWD 保护未更改。")
      return
    }
    lockStep()
    receipt=await command(device,0x12,swd)
  }
  if (receipt.length!==16 || !receipt.some(Boolean)) throw new Error("授权回执无效")
  info=null
  await device.close()
  if (update) {
    step("步骤 2 / 4 · 进入烧录模式","授权成功，请松手",
      "等待 NrfKey DFU 连接。请保持 USB 连接，不要刷新页面。",["approved",waiting()])
    start=performance.now()
    const dfu=await reconnect(DFU)
    step("步骤 2 / 4 · 连接烧录设备","正在连接 NrfKey DFU","无需触摸，请保持 USB 连接。",[waiting()])
    await dfu.open()
    mark("enterDfuMs")
    try {
      $("progress").value=0
      $("percent").textContent="0%"
      step("步骤 3 / 4 · "+update.name,"正在写入固件","请勿拔线或刷新页面。",[writing()],{meter:true})
      await transfer(dfu,update.image,v=>{
        $("progress").value=v
        const percent=Math.floor(v*100)+"%"
        if($("percent").textContent!==percent) $("percent").textContent=percent
        if(v===1) mark("transferMs")
        if(v===1) step("步骤 3 / 4 · "+update.name,"正在校验固件","请保持 USB 连接，等待设备提交固件。",["verify"])
      })
    } finally { await dfu.close() }
    mark("commitMs")
  }
  const label=update?"步骤 4 / 4 · 重启验证":"SWD 调试保护"
  if(!update) {
    // SWD resets into the same PID. Allow the previous interface to disappear.
    step(label,"正在等待设备重启","请保持 USB 连接。",["restart"])
    await sleep(1500)
  }
  device=await reconnect(APP,label,update?["verify","restart"]:["restart"])
  step(label,"已检测到设备","正在核对设备状态和回执，请勿拔线。",["restart"])
  await device.open()
  mark("restartAndReconnectMs")
  info=await confirmChange(device,expected,receipt)
  if(update) {
    mark("receiptMs")
    console.info("NrfKey",update.name,timings)
  }
  legend(info.boot)
  if(update && info.pending) {
    offerUpdate("BOOT 更新成功","BOOT 更新成功，回执已确认。请继续更新 APP，无需重新选择 ZIP。",["restart","ready"],false)
  } else if(update) {
    step("已验证设备回执","更新完成","更新完成，当前发布版本 "+versionText(info.version)+"。",["restart"],{done:true})
  } else {
    step("SWD 调试保护","已配置调试保护","请彻底断电后重新连接。",["restart"],{done:true})
  }
}
$("connect").onclick=action(async()=>{
  const dev=await choose(APP,DFU)
  clearFile()
  info=null
  if(device?.opened) await device.close()
  device=null
  render()
  device=dev.productId===DFU ? await waitForDfuExit() : dev
  await device.open()
  info=await status(device)
  legend(info.boot)
  dismiss()
  message(dev.productId===DFU ? "已退出烧录模式。请检查当前版本，按需重新选择 ZIP 并授权。" : "已连接，请选择 ZIP 更新包。")
})
$("file").onchange=action(async()=>{
  const file=$("file").files[0]
  clearFile()
  if(!file) return
  if(file.size>620000) throw new Error("文件过大")
  bundle=await verify(new Uint8Array(await file.arrayBuffer()),info)
  $("filename").textContent=file.name
  const need=plan(bundle,info)
  if(need.boot || need.app) {
    const instruction=need.boot && need.app ? "先更新 BOOT，重启后再更新 APP。" : "只需更新 "+(need.boot?"BOOT":"APP")+"。"
    offerUpdate("签名校验通过","目标版本 "+versionText(bundle.version)+"。"+instruction,["ready","approved"],need.boot)
  } else message("签名校验通过，两个组件均已是目标版本。")
})
$("updateBoot").onclick=action(()=>maintain(bundle.bootUpdate))
$("updateApp").onclick=action(()=>maintain(bundle.appUpdate))
$("lock").onclick=action(()=>maintain(null))
navigator.hid?.addEventListener("disconnect",e=>{
  if(e.device===device) {
    info=null
    if($("confirmation").open) $("confirmation").close("cancel")
    if(!busy) {dismiss();clearFile()}
    if(!busy) message("USB 已断开，请重新连接。")
    render()
  }
})
if(!navigator.hid) message("WebHID 不可用，请用桌面版 Chrome 或 Edge 通过 localhost 或 HTTPS 打开。",true)
render()
