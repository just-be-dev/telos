import subprocess,sys,statistics as st,os
R=os.path.expanduser('~/work/tools/bench-ref/target/release/telos-bench-ref'); B=os.path.expanduser('~/work/wt/runtime/blood/out/telos-bench')
runs=int(sys.argv[1]); names=sys.argv[2:]
print(f"{'program':16}{'tree ms':>9}{'vm ms':>9}{'blood ms':>10}{'/tree':>7}{'/vm':>7}   RSS MB tree/vm/blood")
for n in names:
    f=os.path.expanduser(f'~/work/tools/bench-telos/{n}.telosc'); res=[]
    for cmd in ([R,'tree',f,str(runs)],[R,'vm',f,str(runs)],[B,f,str(runs)]):
        p=subprocess.run(cmd,capture_output=True,text=True)
        a=p.stdout.split('|')
        if len(a)<4: res.append((float('nan'),0,p.stderr[-200:]+str(p.returncode))); continue
        res.append((st.median(map(float,a[0].split())),int(a[1])/1024,a[3].strip()))
    t,v,b=res
    flag='' if t[2]==b[2]==v[2] else f'  RESULT {t[2]!r} {b[2]!r}'
    print(f"{n:16}{t[0]:9.2f}{v[0]:9.2f}{b[0]:10.2f}{b[0]/t[0]:7.2f}{b[0]/v[0]:7.2f}   {t[1]:.0f}/{v[1]:.0f}/{b[1]:.0f}{flag}")
