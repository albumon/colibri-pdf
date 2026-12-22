// Colibrí y pdf.js en el mismo Chromium: abrir + pintar la página 1 a 1,5×, cada uno en su worker.
const {chromium}=require('playwright'),fs=require('fs'),http=require('http'),path=require('path');
const [,,k0,step]=process.argv.map(Number);
const T={'.mjs':'text/javascript','.html':'text/html','.pdf':'application/pdf','.wasm':'application/wasm'};
const S=http.createServer((q,r)=>{const u=decodeURIComponent(q.url.split('?')[0]);if(u==='/')return r.writeHead(200,{'content-type':'text/html'}).end('<canvas id=c></canvas>');try{const b=fs.readFileSync('.'+u);r.writeHead(200,{'content-type':T[path.extname(u)]||'application/octet-stream'});r.end(b)}catch{r.writeHead(404).end()}}).listen(0);
(async()=>{const P=S.address().port,b=await chromium.launch(),p=await b.newPage();await p.goto(`http://localhost:${P}/`);
const mot=fs.readFileSync('/home/user/colibri-pdf/web/motor.js','utf8'),was=fs.readFileSync('/home/user/colibri-pdf/engine/target/wasm32-unknown-unknown/release/colibri.wasm.opt').toString('base64');
await p.evaluate(async([mot,was])=>{
 const B='/npm/node_modules/pdfjs-dist/';window.J=await import(B+'build/pdf.min.mjs');J.GlobalWorkerOptions.workerSrc=B+'build/pdf.worker.min.mjs';window.W=new J.PDFWorker();await W.promise;
 window.opt={cMapUrl:B+'cmaps/',cMapPacked:true,standardFontDataUrl:B+'standard_fonts/',wasmUrl:B+'wasm/',iccUrl:B+'iccs/',verbosity:0};
 const w=new Worker(URL.createObjectURL(new Blob([mot],{type:'text/javascript'})));const pend=[];w.onmessage=e=>pend.shift()(e.data);window.pide=m=>new Promise(r=>{pend.push(r);w.postMessage(m)});
 await pide({t:'init',mod:await WebAssembly.compile(Uint8Array.from(atob(was),c=>c.charCodeAt(0)))});
 window.limite=(p,ms)=>Promise.race([p,new Promise((_,r)=>setTimeout(()=>r(Error('tiempo')),ms))]);
},[mot,was]);
const R={};const L=Object.keys(JSON.parse(fs.readFileSync('bench/pdfium.json'))).filter((_,i)=>i%step===k0);
for(const n of L){R[n]=await p.evaluate(async n=>{const blob=await(await fetch('/corpus/pdfs/'+n)).blob();let c=[],j=[];const cv=document.getElementById('c');
 for(let k=0;k<3;k++){let t=performance.now();const o=await pide({t:'open',file:blob});if(o.r!==0)return null;const w=Math.round(o.info.w*1.5),h=Math.round(o.info.h*1.5);const r=await pide({t:'render',page:0,scale:1.5,x:0,y:0,w,h});if(r.err)return null;cv.width=w;cv.height=h;cv.getContext('2d').drawImage(r.bmp,0,0);cv.getContext('2d').getImageData(0,0,1,1);c.push(performance.now()-t);r.bmp.close();
  try{await limite((async()=>{t=performance.now();const d=await J.getDocument({data:await blob.arrayBuffer(),worker:W,...opt}).promise;const pg=await d.getPage(1),v=pg.getViewport({scale:1.5});cv.width=Math.round(v.width);cv.height=Math.round(v.height);await pg.render({canvasContext:cv.getContext('2d'),canvas:cv,viewport:v}).promise;cv.getContext('2d').getImageData(0,0,1,1);j.push(performance.now()-t);d.loadingTask.destroy()})(),8000)}catch{return null}}
 return[Math.min(...c),Math.min(...j)]},n).catch(()=>null)}
fs.writeFileSync(`bench/nav${k0}.json`,JSON.stringify(R));await b.close();S.close()})()
