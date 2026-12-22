import json,glob,statistics as s
R={}
for f in glob.glob('bench/nav*.json'): R.update(json.load(open(f)))
v=[(n,*x) for n,x in R.items() if x]; print(len(R),len(v))
for i,k in ((1,'colibri'),(2,'pdf.js')): x=sorted(a[i] for a in v); print(k,'suma',round(sum(x)),'mediana',round(s.median(x),1),'p95',round(x[int(len(x)*.95)]))
print('más rápido en',sum(a[1]<a[2] for a in v)); print(sorted([(round(a[2]/a[1],1)) for a in v])[::max(1,len(v)//12)])
print([(n,round(a),round(b)) for n,a,b in sorted(v,key=lambda a:a[2]-a[1])[:10]])
