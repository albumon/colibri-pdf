import fs from 'fs'; import * as mu from '../npm/node_modules/mupdf/dist/mupdf.js';
const C='corpus/pdfs/',R={};
for(const n of Object.keys(JSON.parse(fs.readFileSync('bench/pdfium.json')))){const b=fs.readFileSync(C+n);let best=0;for(let k=0;k<2;k++){const t=performance.now();try{const d=mu.Document.openDocument(b,'application/pdf');if(d.needsPassword()){break}const p=d.loadPage(0);const x=p.toPixmap(mu.Matrix.scale(1.5,1.5),mu.ColorSpace.DeviceRGB,false,true);x.getPixels();const dt=performance.now()-t;best=best?Math.min(best,dt):dt;x.destroy();p.destroy();d.destroy()}catch(e){break}}if(best)R[n]=best}
fs.writeFileSync('bench/mupdf.json',JSON.stringify(R));console.log(Object.keys(R).length,Object.values(R).reduce((a,b)=>a+b));
