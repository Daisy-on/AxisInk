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
      <label>实验<select id="kind"><option value="density">01　直线分段密度</option><option value="compact">02　指令压缩</option><option value="watch">03　通信监控</option><option value="font">04　字形速度与平滑</option><option value="micro">05　双轴微距离响应</option><option value="shape">06　几何图形与振动</option><option value="rotate">07　同字旋转对照</option><option value="repeat">10　重复定位</option></select></label>
      <span id="shared"><label>执行<select id="lab-group"></select></label>
        <label><input type="checkbox" id="ink">实际落笔</label><label>重复<input id="repeat" type="number" value="3" min="1" max="5">轮</label><label><input type="checkbox" checked id="back">末组返回起点</label></span>
      <div id="linear">
        <label>纸面<select id="axis"><option value="X">X+ 向右</option><option value="Y">Y+ 向下</option></select></label>
        <label>距离<input id="dist" type="number" min="5" max="150" value="10">mm</label>
        <label>进给<input id="feed" type="number" min="300" max="10000" value="1500">mm/min</label>
        <label>步距<select id="lab-step">${[0.1,0.2,0.5,1,2,5].map(n=>`<option>${n}</option>`).join("")}</select>mm</label>
        <label>次数<input type="number" id="lab-count" min="1" max="100" value="10"></label>
        <span id="spacing"><label>段长<select id="segment">${[1,0.5,0.2,0.1,0.05].map(n=>`<option ${n===0.1?"selected":""}>${n}</option>`).join("")}</select>mm</label></span>
      </div>
      <div id="glyph">
        <label>字库<select id="font"></select></label><label>样字<input id="text" value="心永风" maxlength="12" size="12"></label>
        <label>字框<input type="number" id="size" min="3" max="12" value="6">mm</label>

        <label><input type="checkbox" id="lab-turns">转向平滑 V4（0% 不变）</label>
        <label><input type="checkbox" id="lab-compact">无损压缩 G-code（独立于笔记设置）</label>
        <label>平滑<select id="lab-level"><option>0</option><option>50</option><option>100</option></select>%</label>
        <section id="lab-grid"><div>进给 ${[2000,4000,6000,8000,10000].map(n=>`<label><input type="checkbox" name="speed" value="${n}" checked>${n}</label>`).join("")}</div>
        <div>平滑 ${[0,50,100].map(n=>`<label><input type="checkbox" name="level" value="${n}" checked>${n}%</label>`).join("")}</div>
        </section>
      </div>
    </fieldset>
    <div id="hint"></div>
    <section id="lab-preview">
      <b id="lab-summary" aria-live="polite"></b>
      <canvas id="lab-path" width="1100" height="400" style="width:100%;max-height:230px;object-fit:contain;background:#f6f8fc;border-radius:8px"></canvas>
      <small>红点为当前笔尖 · 蓝色为测试轨迹 · 橙色虚线为空移 · X 向右，Y 向下。启动时另行检查实际边界。</small>
      <details><summary>执行顺序</summary><div id="lab-labels"></div></details>
    </section>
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
    const choices={
      density:["整段","1 mm","0.5 mm","0.2 mm","0.1 mm","0.05 mm"],
      compact:["完整指令","省 F","省 G1/F","仅变化轴"],
      micro:["X 同向连续","X 同向独立","X 往复连续","X 往复独立","Y 同向连续","Y 同向独立","Y 往复连续","Y 往复独立"],
      shape:["水平","垂直","45°","15°","75°","圆","正弦","三角波","螺旋","双环"],
      rotate:["0°","90°","180°","270°"],repeat:["左侧接近","右侧接近","上方接近","下方接近"]
    };
    function read(){
      const mode=q("kind").value, glyph=["font","rotate"].includes(mode);
      return {mode,group:q("lab-group").value==="all"?null:Number(q("lab-group").value),
        step:+q("lab-step").value,cycles:+q("lab-count").value,
        smooth_turns:glyph&&q("lab-turns").checked,compact:glyph&&q("lab-compact").checked,
        axis:q("axis").value,distance:+q("dist").value,feed:+q("feed").value,
        segment:+q("segment").value,repeats:+q("repeat").value,back:q("back").checked,
        font:q("font").value,text:q("text").value,size:+q("size").value,ink:q("ink").checked,
        speeds:mode==="rotate"?[+q("feed").value]:checked("speed"),
        levels:mode==="rotate"?[+q("lab-level").value]:checked("level"),paper:[+state.noteParams.pageWidthMm,+state.noteParams.pageHeightMm]};
    }
    let ready="",ticket=0,delay,summary="";
    function draw({points,labels},r){
      const canvas=q("lab-path"), c=canvas.getContext("2d");
      let x0=0,x1=0,y0=0,y1=0,far=0;
      for(const [x,y] of points){
        x0=Math.min(x0,x);x1=Math.max(x1,x);y0=Math.min(y0,y);y1=Math.max(y1,y);far=Math.max(far,Math.hypot(x,y));
      }
      const scale=Math.min(1020/(x1-x0),324/(y1-y0));
      c.setTransform(1,0,0,1,0,0);c.clearRect(0,0,1100,400);
      c.translate(550-(x1+x0)*scale/2,200-(y1+y0)*scale/2);
      c.lineWidth=2;c.strokeStyle="#93a4b544";c.beginPath();
      const grid=Math.max(0.1,10**Math.ceil(Math.log10(35/scale)));
      for(let x=0;x<=x1+grid;x+=grid){c.moveTo(x*scale,-400);c.lineTo(x*scale,400)}
      for(let y=0;y<=y1+grid;y+=grid){c.moveTo(-1100,y*scale);c.lineTo(1100,y*scale)}
      c.stroke();
      for(const ink of [false,true]){
        c.strokeStyle=ink?"#2762dc":"#c38331";c.setLineDash(ink?[]:[8,6]);c.lineWidth=ink?3:2;
        c.beginPath();c.moveTo(0,0);
        for(const [x,y,stroke] of points){
          if(ink===stroke)c.lineTo(x*scale,y*scale);else c.moveTo(x*scale,y*scale);
        }
        c.stroke();
      }
      const dot=(x,y,color)=>{c.fillStyle=color;c.beginPath();c.arc(x*scale,y*scale,7,0,Math.PI*2);c.fill()};
      if(r.mode==="repeat")dot(r.distance/2,r.distance/2,"#2762dc");
      dot(0,0,"#cf3344");
      const [ex,ey]=points.at(-1);
      summary=[r.ink?"实际落笔":"抬笔空跑",labels.length+" 组","相对起点（mm）",
        x0<0?"← "+(-x0).toFixed(2):"",x1>0?"→ "+x1.toFixed(2):"",
        y0<0?"↑ "+(-y0).toFixed(2):"",y1>0?"↓ "+y1.toFixed(2):"",
        "最远 "+far.toFixed(2),"终点 ("+ex.toFixed(2)+", "+ey.toFixed(2)+")"].filter(Boolean).join("　");
      q("lab-summary").textContent=summary+(r.back?" · 末组返回":" · 不返回");
      q("lab-labels").textContent=labels.join("　/　");
      canvas.hidden=false;
    }
    function describe(e){
      const mode=q("kind").value,watch=mode==="watch",font=mode==="font",rotate=mode==="rotate";
      const changed=!e||e.target===q("kind");
      if(changed){
        q("ink").checked=false;q("repeat").value=1;q("dist").value=10;
        q("lab-count").value=mode==="micro"?10:1;
      }
      const groups=font?checked("speed").flatMap(f=>checked("level").map(v=>"F"+f+" · "+v+"%")):choices[mode]||[];
      const menu=q("lab-group");
      if(changed||["speed","level"].includes(e?.target.name)){
        menu.replaceChildren(...groups.map((s,i)=>new Option(s,i)),new Option("全部组","all"));
        menu.selectedIndex=0;
      }
      q("shared").hidden=q("lab-preview").hidden=watch;
      q("linear").hidden=watch||font;
      q("axis").parentElement.hidden=!["density","compact"].includes(mode);
      q("dist").parentElement.hidden=rotate||mode==="micro";
      q("dist").min=mode==="shape"?2:5;
      q("dist").max=["shape","repeat"].includes(mode)?20:150;
      q("glyph").hidden=!font&&!rotate;
      q("lab-grid").hidden=!font;q("lab-level").parentElement.hidden=!rotate;
      q("spacing").hidden=mode!=="compact";
      q("lab-count").parentElement.hidden=!["micro","repeat"].includes(mode);
      q("lab-step").parentElement.hidden=mode!=="micro";
      const r=read();
      const tips={
        watch:"监控期间可关闭面板，照常书写。启动将替换上次数据。",
        density:"同一直线按不同段长拆分。落笔时各组重叠。",
        compact:"同一路径对比模态指令。落笔时各组重叠。",
        micro:"次数为移动段数，往复每两段回到原位。独立模式段间停 200 ms，计入耗时。往复落笔会重复描线。同向累计最多 20 mm。",
        shape:"距离为图形框边长或圆直径（2–20 mm）。落笔时分格排列，空跑时重合。",
        rotate:"同一稿件按顺时针旋转，固定字形与笔顺。落笔时各组分开排布。",
        repeat:"距离为测试框边长。每轮从中心往返指定次数，最后在中心打一次点。请对照纸面墨点判断偏差，空跑只核对控制器坐标。"
      };
      q("hint").textContent=tips[mode];
      ready="";clearTimeout(delay);
      const id=++ticket;
      q("lab-path").hidden=true;q("lab-labels").textContent="";
      q("lab-summary").textContent="正在计算轨迹…";
      if(!form.disabled)start.disabled=!watch;
      if(watch)return;
      delay=setTimeout(async()=>{
        try{
          if([...form.querySelectorAll("input[type=number]")].some(el=>el.offsetParent!==null&&(!el.value||!el.validity.valid)))throw Error("请检查数值范围");
          const plan=await call("preview",r);
          if(id!==ticket||closed)return;
          draw(plan,r);ready=JSON.stringify(r);start.disabled=busy||form.disabled;
        }catch(err){if(id===ticket)q("lab-summary").textContent=String(err)}
      },180);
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
    let hasPaper=false,paperCheck=true,blocked=false;
    let running=false,watch=false,closed=false,busy=false;
    function render(s){
      hasPaper=s.hasPaper;
      paperCheck=s.paperCheck;
      running=s.running;
      watch=s.watch&&!running;
      form.disabled=running||watch;
      x.disabled=running;
      start.hidden=running;
      start.disabled=!watch && q("kind").value!=="watch" && !ready;
      start.textContent=watch?"停止监控":q("kind").value==="watch"?"开启监控":"开始实验";
      q("halt").hidden=q("reset").hidden=!running;
      q("csv").disabled=running||watch||!(s.rows.length||s.samples);
      q("phase").textContent=blocked?"本次实验未启动"+(s.rows.length?" · 下方为上次数据，可导出":""):(s.message||"等待实验")+(running?`　已完成 ${s.rows.length} / ${s.rows.length+s.remaining}`:"");
      q("lab-live").hidden=blocked;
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
        if(!closed&&n===seq){if(op==="start"||op==="watch")blocked=false;render(info);}
      }catch(e){
        if(!closed&&n===seq){if(op==="start"){blocked=true;q("phase").textContent="本次实验未启动";q("lab-live").hidden=true;}warning.textContent=String(e);form.disabled=running||watch;x.disabled=running;start.disabled=!watch && q("kind").value!=="watch" && !ready;}
      }finally{if(n===seq)busy=false;}
    }
    start.onclick=()=>{
      if(watch)return action("unwatch");
      const r=read();
      if(r.mode!=="watch" && ready!==JSON.stringify(r)){describe({});return}
      r.confirmed_unmarked_paper=r.ink&&!hasPaper;
      const paperNote=!r.ink?"":!hasPaper?"纸张未标定。本次仅检查导轨，确认纸张覆盖全部实验轨迹后继续。":!paperCheck?"纸张保护已关闭，请确认放纸范围。":"已标定纸张，启动前将检查纸张与导轨边界。";
      if(r.mode!=="watch"&&!confirm(summary+(r.back?" · 末组返回":" · 不返回")+"\n"+q("hint").textContent+"\n"+paperNote+"\n请确认抬笔高度、笔尖位置和沿途无夹具。开始后会替换旧数据，立即运行？"))return;
      if(r.mode==="watch" && !confirm("开启监控会替换上一轮数据。继续吗？"))return;
      form.disabled=start.disabled=x.disabled=true;
      lastCount=-1;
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
      closed=true;clearTimeout(delay);
      clearInterval(timer);
      x.disabled=false;
      if(running)call("stop").catch(console.error);
    });
  },{wide:true,noEscape:true});
}
