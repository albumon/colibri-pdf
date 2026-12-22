import sys,os,subprocess,json,time
from multiprocessing.pool import ThreadPool
import numpy as np
from PIL import Image
C='corpus/pdfs/'; B='/home/user/colibri/engine/target/release/colibri'
def f(n):
    o=f'cmp/our/{n}-'; t=time.time()
    try: r=subprocess.run([B,'dibuja',C+n,'--paginas','1','--escala','1','--hilos','1','--salida',o],capture_output=True,timeout=15); err=r.stderr.decode()[:200] if r.returncode else ''
    except subprocess.TimeoutExpired: return n,999,'TIMEOUT',15
    t=time.time()-t; ref=f'cmp/ref/{n}.png'; p=o+'0001.ppm'
    if err: return n,(998 if os.path.exists(ref) else -1),err.replace('\n',' '),t
    if not os.path.exists(p): return n,(997 if os.path.exists(ref) else -1),'sin salida',t
    a=Image.open(p); 
    if not os.path.exists(ref): os.remove(p); return n,-1,'solo nosotros',t
    b=Image.open(ref); s=''
    if abs(a.width-b.width)>1 or abs(a.height-b.height)>1: s=f'tam {a.size} {b.size}'
    if a.size!=b.size: b=b.resize(a.size)
    w,h=max(1,a.width//4),max(1,a.height//4)
    x=np.asarray(a.resize((w,h),Image.BOX),float); y=np.asarray(b.resize((w,h),Image.BOX),float)
    d=np.abs(x-y).max(axis=2); sc=float((d>48).mean()*100+d.mean()/4)
    a.save(f'cmp/our/{n}.png'); os.remove(p)
    return n,sc,s,t
L=sys.argv[1:] or sorted(os.listdir(C))
t=time.time()
with ThreadPool(4) as q: R=q.map(f,L,1)
R.sort(key=lambda r:-r[1]); json.dump(R,open('cmp/res.json','w'))
if len(L)>5:
  v=[r[1] for r in R if r[1]>=0]
  print('t',round(time.time()-t),'n',len(v),'fallos',sum(x>900 for x in v),'>10:',sum(x>10 for x in v),'>3:',sum(x>3 for x in v),'>1:',sum(x>1 for x in v),'mediana',np.median(v))
for r in R[:int(os.environ.get('N',70))]: print(r[0][:50],round(r[1],2),r[2][:110],round(r[3],2))
print('lentos',[(r[0],round(r[3],1)) for r in R if r[3]>2])
