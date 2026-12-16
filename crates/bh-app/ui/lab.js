export function labUi(openModal,state,invoke) {
  openModal("运动性能实验室", (body, foot, close, onClean) => {
    body.innerHTML = `<style>
      #lab-form{border:none;padding:0;margin:0}
      #lab-form label{display:inline-flex;gap:6px;align-items:center;margin:5px 10px 5px 0}
      #lab-form input:not([type=checkbox]),#lab-form select{width:auto;max-width:230px;padding:5px;border:1px solid #8885;border-radius:6px;background:transparent;color:inherit}
      #lab-form option{color:CanvasText;background:Canvas}
      #lab-form input[type=number]{max-width:86px}
      #lab-area{font-size:14px;line-height:1.65;font-variant-numeric:tabular-nums}
      #lab-area [hidden]{display:none}
      #lab-area table{width:100%;font-size:13px;text-align:right;border-collapse:collapse}
      #lab-area td,#lab-area th{border-bottom:1px solid #8883;padding:4px}
      #lab-area :is(td,th):first-child{text-align:left}
      #lab-area summary{cursor:pointer}
      #lab-live{white-space:pre-line;margin:8px 0}
    </style>
    <div id="lab-area">
    <fieldset id="lab-form">
      <label>实验<select id="kind"><option value="density">01　直线分段密度</option><option value="compact">02　指令压缩</option><option value="watch">03　通信监控</option><option value="font">04　字形速度与平滑</option></select></label>
      <span id="shared"><label>重复<input id="repeat" type="number" value="3" min="1" max="5">轮</label><label><input type="checkbox" checked id="back">末组返回起点</label></span>
      <div id="linear">
        <label>纸面<select id="axis"><option value="X">X+ 向右</option><option value="Y">Y+ 向下</option></select></label>
        <label>距离<input id="dist" type="number" min="5" max="150" value="100">mm</label>
        <label>进给<input id="feed" type="number" min="300" max="10000" value="10000">mm/min</label>
        <span id="spacing"><label>段长<select id="segment">${[1,0.5,0.2,0.1,0.05].map(n=>`<option ${n===0.1?"selected":""}>${n}</option>`).join("")}</select>mm</label></span>
      </div>
      <div id="glyph">
        <label>字库<select id="font"></select></label><label>样字<input id="text" value="心永风" maxlength="12" size="12"></label>
        <label>字框<input type="number" id="size" min="3" max="12" value="6">mm</label>
        <label><input type="checkbox" id="ink">实际落笔</label>
        <label><input type="checkbox" id="lab-turns">转向平滑 V4（0% 不变）</label>
        <label><input type="checkbox" id="lab-compact">无损压缩 G-code（独立于笔记设置）</label>
        <div>进给 ${[2000,4000,6000,8000,10000].map(n=>`<label><input type="checkbox" name="speed" value="${n}" checked>${n}</label>`).join("")}</div>
        <div>平滑 ${[0,50,100].map(n=>`<label><input type="checkbox" name="level" value="${n}" checked>${n}%</label>`).join("")}</div>
      </div>
    </fieldset>
    <div id="hint"></div>
    <section class="card" style="padding:12px;margin:12px 0">
      <b id="phase"></b><div id="lab-live"></div>
      <small>速率为当前阶段平均值。Bf 显示规划 / 接收空位，缺失字段显示 —。时间取自软件收发和状态轮询。</small>
    </section>
    <div id="data"></div>
    </div>`;
    foot.innerHTML=`<span style="color:#e05252;flex:1" role="alert"></span>
      <button class="btn" id="csv">导出 CSV</button>
      <button class="btn btn-primary" id="start">开始实验</button>
      <button class="btn" id="halt">停止实验</button>
      <button class="btn" id="reset" style="background:#bf2335;color:white">紧急停止</button>`;
    const q=id=>document.getElementById(id);
    const warning=foot.querySelector("span");
    const call=(op,request=null)=>invoke("motion_lab",{op,request});
    const form=q("lab-form"), start=q("start"), x=q("modal-close");
    for (const name of state.fonts) q("font").add(new Option(name,name));
    const preferred=state.fonts.find(n=>n.includes("3500")&&n.includes("快写"));
    if(preferred) q("font").value=preferred;
    const checked=name=>Array.from(form.querySelectorAll(`[name=${name}]:checked`),i=>+i.value);
    function read(){
      const mode=q("kind").value;
      return {mode,smooth_turns:mode==="font"&&q("lab-turns").checked,compact:mode==="font"&&q("lab-compact").checked,axis:q("axis").value,distance:+q("dist").value,feed:+q("feed").value,
        segment:+q("segment").value,repeats:+q("repeat").value,back:q("back").checked,
        font:q("font").value,text:q("text").value,size:+q("size").value,ink:mode==="font"&&q("ink").checked,
        speeds:checked("speed"),levels:checked("level"),paper:[+state.noteParams.pageWidthMm,+state.noteParams.pageHeightMm]};
    }
    function describe(){
      const r=read(), watch=r.mode==="watch", font=r.mode==="font";
      q("linear").hidden=watch||font;
      q("glyph").hidden=!font;
      q("spacing").hidden=r.mode!=="compact";
      q("shared").hidden=watch;
      const count=r.repeats*(font?r.levels.length*r.speeds.length:r.mode==="density"?6:4);
      const pitch=r.size+2;
      const detail=font?`${r.smooth_turns?"V4":"V3"} · ${r.compact?"无损压缩":"完整指令"} · ${r.ink?"实际落笔，每组另起一行":"抬笔模拟，各组重叠"}，从笔尖向右下约 ${Math.max(0,r.text.length*pitch-2)} × ${Math.max(0,(r.ink?count:1)*pitch-2)} mm。字距 2 mm，按所选进给依次比较平滑档位。`:
        `抬笔，从当前笔尖沿纸面 ${r.axis}+ 移动 ${r.distance} mm。`+
        (r.mode==="density"?"按整段、1、0.5、0.2、0.1、0.05 mm 分段。":"依次发送完整指令、省 F、省 G1 和 F、仅变化轴。需要固件支持模态指令。");
      q("hint").textContent=watch?"开启后可关闭面板，照常书写，再回来停止监控并导出。开启监控或新实验会替换上次数据。":
        `${detail}共 ${count} 组，组间自动返回，${r.back?"最后返回起点":"最后停在终点"}。`;
      if(!form.disabled) start.textContent=watch?"开启监控":"开始实验";
    }
    form.oninput=describe;
    describe();
    const fmt=n=>n==null?"—":n.toFixed(1);
    function table(head,rows){
      return `<table><thead><tr>${head.map(t=>`<th>${t}</th>`).join("")}</tr></thead><tbody>${rows.map(row=>`<tr>${row.map(t=>`<td>${t}</td>`).join("")}</tr>`).join("")}</tbody></table>`;
    }
    let lastCount=-1;
    function results(rows){
      if(lastCount===rows.length) return;
      lastCount=rows.length;
      const groups=new Map();
      for(const r of rows){
        const key=r.label.replace(/^第\d+组 /,"").replace(/ #\d+$/,"");
        if(!groups.has(key)) groups.set(key,[]);
        groups.get(key).push(r.idle);
      }
      const medians=Array.from(groups,([name,list])=>{
        list.sort((a,b)=>a-b);
        const i=list.length>>1;
        return [name,list.length,(list[i]+list[(list.length-1)>>1])/2];
      });
      const max=Math.max(1,...medians.map(a=>a[2]));
      q("data").innerHTML=rows.length?table(["分组","次数","耗时中位数 ms","相对耗时"],medians.map(([k,n,v])=>[k,n,fmt(v),`<div style="width:120px;display:inline-block"><div style="height:8px;background:#4285ed;border-radius:4px;width:${100*v/max}%"></div></div>`]))+
        `<details><summary>逐组数据 · 从开始到各阶段的时间（ms）</summary>${table(["实验","行","字节","末次入队","末次确认","空闲","平均确认延迟"],rows.map(r=>[r.label,r.lines,r.bytes,fmt(r.send),fmt(r.ack),fmt(r.idle),fmt(r.latency)]))}</details>`:"";
    }
    let running=false,watch=false,closed=false,busy=false;
    function render(s){
      running=s.running;
      watch=s.watch&&!running;
      form.disabled=running||watch;
      x.disabled=running;
      start.hidden=running;
      start.disabled=false;
      start.textContent=watch?"停止监控":q("kind").value==="watch"?"开启监控":"开始实验";
      q("halt").hidden=q("reset").hidden=!running;
      q("csv").disabled=running||watch||!(s.rows.length||s.samples);
      q("phase").textContent=(s.message||"等待实验")+(running?`　已完成 ${s.rows.length} / ${s.rows.length+s.remaining}`:"");
      const sec=s.elapsed/1000;
      q("lab-live").textContent=`${s.baud} baud　发送 ${s.tx} B / ${s.sent} 行　确认 ${s.acks}　在途 ${s.inflight}　采样 ${s.samples} 次
${sec?Math.round(s.tx/sec):0} B/s　${sec?Math.round(s.sent/sec):0} 行/s　平均确认 ${fmt(s.latency)} ms　进给 ${s.fs??"—"}　Bf ${s.bf?.join(" / ")??"—"}`;
      results(s.rows);
    }
    let seq=0;
    async function action(op,request){
      const n=++seq;
      if(op!=="status") warning.textContent="";
      busy=true;
      try{
        const info=await call(op,request);
        if(!closed&&n===seq)render(info);
      }catch(e){
        if(!closed&&n===seq){warning.textContent=String(e);x.disabled=running;start.disabled=false;}
      }finally{if(n===seq)busy=false;}
    }
    start.onclick=()=>{
      if(watch)return action("unwatch");
      const r=read();
      if(r.mode!=="watch"&&!confirm(q("hint").textContent+"\n请确认抬笔高度、笔尖位置和沿途无夹具。开始后会替换旧数据，立即运行？"))return;
      start.disabled=x.disabled=true;
      return r.mode==="watch"?action("watch"):action("start",r);
    };
    q("halt").onclick=()=>action("stop");
    q("reset").onclick=()=>action("emergency");
    q("csv").onclick=async()=>{
      try{if(await invoke("export_lab"))warning.textContent="已导出";}
      catch(e){warning.textContent=String(e);}
    };
    start.disabled=true;
    action("status");
    const timer=setInterval(()=>{if(!busy)action("status");},250);
    onClean(()=>{
      closed=true;
      clearInterval(timer);
      x.disabled=false;
      if(running)call("stop").catch(console.error);
    });
  },{wide:true,noEscape:true});
}
