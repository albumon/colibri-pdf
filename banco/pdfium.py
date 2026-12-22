import pypdfium2 as P,os,time,json,sys
C='corpus/pdfs/'; J='bench/pdfium.jsonl'; R=dict(json.loads(l) for l in open(J)) if os.path.exists(J) else {}; F=open(J,'a')
for n in sorted(os.listdir(C)):
    if n.startswith('issue19517') or n in R: continue
    F.write(json.dumps([n,None])+'\n'); F.flush(); best=None
    for _ in range(2):
        t=time.perf_counter()
        try:
            d=P.PdfDocument(C+n); p=d[0]
            if p.get_width()*p.get_height()>9e6: break
            b=p.render(scale=1.5,rev_byteorder=False); dt=(time.perf_counter()-t)*1e3
        except Exception: break
        best=dt if best is None else min(best,dt)
    if best: F.write(json.dumps([n,best])+'\n'); F.flush()
F.close(); R=dict(json.loads(l) for l in open(J)); print('sin dato',[k for k,v in R.items() if v is None][:60]); R={k:v for k,v in R.items() if v}; json.dump(R,open('bench/pdfium.json','w')); print(len(R),sum(R.values()))
