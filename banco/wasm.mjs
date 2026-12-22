import fs from 'fs';
const W=new WebAssembly.Module(fs.readFileSync('/home/user/colibri/engine/target/wasm32-unknown-unknown/release/colibri.wasm.opt'));
let B,e;const mem=()=>new Uint8Array(e.memory.buffer);
e=new WebAssembly.Instance(W,{h:{read:(o,p,n)=>mem().set(B.subarray(o,o+n),p),glyph:()=>0,log:()=>{}}}).exports;
const C='corpus/pdfs/',R={};
for(const n of Object.keys(JSON.parse(fs.readFileSync('bench/pdfium.json')))){B=fs.readFileSync(C+n);let best=0;for(let k=0;k<2;k++){const t=performance.now();e.buf(0);if(e.open(B.length))break;const l=e.query(0,0);const i=JSON.parse(new TextDecoder().decode(mem().slice(e.out(),e.out()+l)));e.render(0,1.5,0,0,Math.round(i.w*1.5),Math.round(i.h*1.5),0);const dt=performance.now()-t;best=best?Math.min(best,dt):dt}if(best)R[n]=best}
fs.writeFileSync('bench/wasm.json',JSON.stringify(R));console.log(Object.keys(R).length,Object.values(R).reduce((a,b)=>a+b));
