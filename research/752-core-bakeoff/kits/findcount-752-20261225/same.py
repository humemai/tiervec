"""same.py NAME SO PARAMS THREADS N SEEDS ROUNDS: one stream of real vectors (build, changes, rebuild, changes), the same for every library. After each
round every live row is asked for by its own vector. No kill, no save, no second thread."""
import ctypes as C, json, sys, os
for k in ('OPENBLAS_NUM_THREADS','OMP_NUM_THREADS','MKL_NUM_THREADS'): os.environ[k]='2'
import fcntl; one=open(sys.argv[8],'w'); fcntl.flock(one,fcntl.LOCK_EX)  # one at a time
import numpy as np
name,so,params,threads,n,seeds,rounds=sys.argv[1:8]; n=int(n); D=768
P,Q=os.environ['POOL'],os.environ['QUERIES']; N=min((os.path.getsize(P)-8)//(4*D),200000); pool=np.memmap(P,dtype='<f4',mode='r',offset=8,shape=(N,D)); qs=np.array(np.memmap(Q,dtype='<f4',mode='r',offset=8)[:200*D]).reshape(200,D)
# user instructions of this process with all its threads: opened before the library is loaded, threads that start later are counted too
libc=C.CDLL(None,use_errno=True); fds=[]
for p in ('cpu_core','cpu_atom','cpu'):
    f=f'/sys/bus/event_source/devices/{p}/type'
    if os.path.exists(f):
        a=bytearray(128); a[0:4]=int(open(f).read()).to_bytes(4,'little'); a[4:8]=(128).to_bytes(4,'little'); a[8:16]=(0xc0).to_bytes(8,'little'); a[40:48]=(1<<1|1<<5|1<<6).to_bytes(8,'little')
        d=libc.syscall(298,(C.c_char*128).from_buffer(a),0,-1,-1,0)
        if d>=0: fds.append(d)
def instr(): return sum(int.from_bytes(os.read(d,8),'little') for d in fds)
L=C.CDLL(so); u64=C.c_uint64; vp=C.c_void_p
L.bk_last_error.restype=C.c_char_p; L.bk_last_error.argtypes=[vp]
fp=np.ctypeslib.ndpointer('f4',flags='C'); up=np.ctypeslib.ndpointer('u8',flags='C')
L.bk_open.argtypes=[C.c_uint32,C.c_int,C.c_char_p,C.c_uint32,C.POINTER(vp)]; L.bk_build.argtypes=[vp,u64,up,fp]; L.bk_add.argtypes=[vp,u64,fp]; L.bk_update.argtypes=[vp,u64,fp]; L.bk_remove.argtypes=[vp,u64]
L.bk_search.argtypes=[vp,fp,C.c_uint32,C.c_double,up,fp,C.POINTER(C.c_uint32)]; L.bk_maintain.argtypes=[vp,u64,C.POINTER(C.c_uint32)]; L.bk_close.argtypes=[vp]
L.bk_capabilities.restype=C.c_char_p; caps=json.loads(L.bk_capabilities())
full=float(os.environ.get('FULL','1'))
def ok(h,r):
    if r: raise SystemExit(f'{name}: error {r} {L.bk_last_error(h)}')
def vec(i): return np.ascontiguousarray(pool[i],dtype='f4').copy()
def new(live):
    h=vp(); ok(None,L.bk_open(D,1,json.dumps({**json.loads(params),'capacity_hint':2*n+(8000 if int(rounds)<0 else 0)}).encode(),int(threads),C.byref(h)))
    ids=np.fromiter(live,dtype='u8'); vs=np.ascontiguousarray(pool[np.fromiter(live.values(),dtype='i8')],dtype='f4')
    ok(h,L.bk_build(h,len(ids),ids,vs)); keep.append(vs); return h
def maintain(h):
    w=C.c_uint32(1)
    if caps.get('maintain'):
        for _ in range(10000):
            ok(h,L.bk_maintain(h,1000000,C.byref(w)))
            if not w.value: break
def change(h,live,rng,count,only=None):
    ids=list(live)
    for _ in range(count):
        kind=rng.integers(100) if only is None else only; at=int(rng.integers(len(ids))); pi=int(rng.integers(n,N)); v=vec(pi); keep.append(v)
        if kind<40:
            id=change.next; change.next+=1; ids.append(id); ok(h,L.bk_add(h,id,v)); live[id]=pi
        elif kind<70:
            id=ids[at]
            if caps['native_update']: ok(h,L.bk_update(h,id,v))
            else: ok(h,L.bk_remove(h,id)); ok(h,L.bk_add(h,id,v))
            live[id]=pi
        else:
            id=ids[at]; ids[at]=ids[-1]; ids.pop(); ok(h,L.bk_remove(h,id)); del live[id]
out=np.zeros(10,'u8'); dist=np.zeros(10,'f4'); m=C.c_uint32()
def ask(h,q,e):
    ok(h,L.bk_search(h,q,10,float(e),out,dist,C.byref(m))); return out[:m.value]
def check(h,live,what):
    ids=np.fromiter(live,dtype='u8'); vs=np.ascontiguousarray(pool[np.fromiter(live.values(),dtype='i8')],dtype='f4')
    nv=vs/np.linalg.norm(vs,axis=1,keepdims=True); top=[set(ids[np.argpartition(-(nv@q),10)[:10]].tolist()) for q in qs]
    res=[]; last=[]; miss=[]
    for e in (10,32,46,64,128,320):
        lost=0
        for id,v in zip(ids,vs):
            g=ask(h,v,e)
            if id not in g:
                lost+=1
                if e==320: last.append(v)
                if e==320: miss.append(id)
        gone=0; hit=0
        for q,t in zip(qs,top):
            g=ask(h,q,e).tolist(); hit+=len(t.intersection(g)); gone+=sum(x not in live for x in g)
        res.append((e,lost,round(hit/2000,3))); assert gone==0
    # of those not found at 320: found by a beam as long as FULL of the rows (all of them: the walk then visits every row that it can reach)
    cut=sum(int(id not in ask(h,v,max(320,full*len(live)))) for id,v in zip(miss,last))
    walk=None
    if hasattr(L,'bk_unreached'):  # rows in graphs, no list names them, no walk from the entry row, the same with the upper layers, graphs
        w=np.zeros(5,'u8'); L.bk_unreached.argtypes=[vp,up]; ok(h,L.bk_unreached(h,w)); walk=w.tolist()
    print(json.dumps({'walk':walk,'name':name,'n':n,'seed':seed,'at':what,'live':len(live),'effort_lost_recall':res,'not_found_full_beam':cut,'full_share':full,'instr_per_change':cost.pop('x',None)}),flush=True)
def costs(seed):
    """one build of rows drawn at random, 2,000 adds, 2,000 updates: instructions of each, rows not found, and what a search costs at each beam"""
    M=2000; Q=np.ascontiguousarray(np.memmap(os.environ['QUERIES'],dtype='<f4',mode='r',offset=8)[:1000*D]).reshape(1000,D).copy()
    rng=np.random.default_rng(seed); live={i+1:int(p) for i,p in enumerate(rng.choice(N,n,replace=False))}
    def ladder(h):
        ids=np.fromiter(live,dtype='u8'); vs=np.ascontiguousarray(pool[np.fromiter(live.values(),dtype='i8')],dtype='f4'); nv=vs/np.linalg.norm(vs,axis=1,keepdims=True)
        S=nv@Q.T; top=[set(ids[np.argpartition(-S[:,j],10)[:10]].tolist()) for j in range(len(Q))]
        a=instr()
        for q in Q: L.bk_last_error(h); out[:10]
        base=(instr()-a)/len(Q); rows=[]
        for e in (10,14,20,28,34,40,46,52,58,64,72,80,92,104,120,140,170,200):
            for q in Q[:50]: ask(h,q,e)
            got=[]; a=instr()
            for q in Q: got.append(ask(h,q,e).copy())
            used=(instr()-a)/len(Q)-base; rows.append((e,round(sum(len(t.intersection(g.tolist())) for t,g in zip(top,got))/(10*len(Q)),4),round(used)))
        return rows
    def note(what,**k): print(json.dumps({'name':name,'n':n,'seed':seed,'at':what,'live':len(live),**k}),flush=True)
    a=instr(); h=new(live); used=instr()-a; note('build cost',instr_per_row=round(used/n)); check(h,live,'fresh'); note('search, fresh',ladder=ladder(h))
    for what,kind in (('add',0),('update',50)):
        a=instr(); change(h,live,rng,M,kind); maintain(h); note(what+' cost',instr_per_row=round((instr()-a)/M)); check(h,live,'after '+what+'s'); note('search, after '+what+'s',ladder=ladder(h))
    L.bk_close(h)
cost={}
for seed in map(int,seeds.split(',')):
    keep=[]; rng=np.random.default_rng(seed); live={i+1:i for i in range(n)}; change.next=10_000_000
    if int(rounds)==-2:  # hard: 80% of the rows are new or updated between two searches, and as many leave as come
        keep=[]; change.next=10_000_000; live={i+1:int(p) for i,p in enumerate(rng.choice(N,n,replace=False))}; h=new(live); check(h,live,'fresh')
        for r in range(4):
            change(h,live,rng,n*3//10,0); change(h,live,rng,n//2,50); change(h,live,rng,n*3//10,99); maintain(h); check(h,live,f'round {r+1}')
        L.bk_close(h); h=new(live); check(h,live,'fresh at the end'); L.bk_close(h); continue
    if int(rounds)==-3:  # the changes of the cost kind, then a fresh build of the same final rows
        keep=[]; change.next=10_000_000; live={i+1:int(p) for i,p in enumerate(rng.choice(N,n,replace=False))}; h=new(live)
        for kind,what in ((0,'after adds'),(50,'after updates')): change(h,live,rng,2000,kind); maintain(h); check(h,live,what)
        L.bk_close(h); h=new(live); check(h,live,'fresh at the end'); L.bk_close(h); continue
    if int(rounds)<0: keep=[]; change.next=10_000_000; costs(seed); continue
    if int(rounds)==0:  # fresh builds only: rows drawn from the whole pool
        live={i+1:int(p) for i,p in enumerate(rng.choice(N,n,replace=False))}; h=new(live); check(h,live,'fresh'); L.bk_close(h); continue
    h=new(live); check(h,live,'build')
    change(h,live,rng,1000); maintain(h); L.bk_close(h)
    h=new(live); check(h,live,'rebuild')
    spent=0
    for r in range(int(rounds)):
        a=instr(); change(h,live,rng,600); maintain(h); spent+=instr()-a
        cost['x']=round(spent/600/(r+1))
        if r in (0,2,int(rounds)-1): check(h,live,f'round {r+1}')
    cost.clear(); L.bk_close(h); h=new(live); check(h,live,'fresh at the end'); L.bk_close(h)
