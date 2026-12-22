import json,statistics as s
L={k:json.load(open(f'bench/{k}.json')) for k in ['pdfium','nativo','mupdf','wasm']}
K=set.intersection(*[set(v) for v in L.values()]); print({k:len(v) for k,v in L.items()},len(K))
for k,v in L.items(): x=[v[n] for n in K]; print(k,'suma',round(sum(x)),'mediana',round(s.median(x),2),'p95',round(sorted(x)[int(len(x)*.95)],1))
for a,b in [('nativo','pdfium'),('wasm','mupdf')]:
    print(a,'más rápido que',b,'en',sum(L[a][n]<L[b][n] for n in K)); print(sorted([(round(L[a][n]-L[b][n]),n,round(L[a][n]),round(L[b][n])) for n in K],reverse=True)[:14])
