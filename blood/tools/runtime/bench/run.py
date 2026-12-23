"""Time compiled programs on Rust's two engines and ours: run.py RUNS NAME... reads NAME.telosc beside this file."""
import json,subprocess,sys,statistics as st,os
H=os.path.dirname(os.path.abspath(__file__))
R=os.path.join(H,'../../reference/bench-ref/target/release/telos-bench-ref'); B=os.path.join(H,'../../../out/telos-bench')
runs=sys.argv[1]; names=sys.argv[2:]

def rust(engine,f):
    p=subprocess.run([R,engine,f,runs],capture_output=True,text=True)
    a=p.stdout.split('|')
    if len(a)<4: return float('nan'),0,p.stderr[-200:]+str(p.returncode)
    return st.median(map(float,a[0].split())),int(a[1])/1024,a[3].strip()

def blood(f):
    p=subprocess.run([B,f,'main','0','0',runs,runs],capture_output=True,text=True)
    if p.returncode: return float('nan'),0,p.stderr[-200:]+str(p.returncode)
    a=json.loads(p.stdout)
    # Rust's side prints the first 60 characters.
    return st.median(a['wall_ns'])/1e6,(a['peak_rss_bytes'] or 0)/1e6,a['result'][:60]

print(f"{'program':16}{'tree ms':>9}{'vm ms':>9}{'blood ms':>10}{'/tree':>7}{'/vm':>7}   RSS MB tree/vm/blood")
for n in names:
    f=os.path.join(H,f'{n}.telosc')
    t,v,b=rust('tree',f),rust('vm',f),blood(f)
    flag='' if t[2]==b[2]==v[2] else f'  RESULT {t[2]!r} {b[2]!r}'
    print(f"{n:16}{t[0]:9.2f}{v[0]:9.2f}{b[0]:10.2f}{b[0]/t[0]:7.2f}{b[0]/v[0]:7.2f}   {t[1]:.0f}/{v[1]:.0f}/{b[1]:.0f}{flag}")
