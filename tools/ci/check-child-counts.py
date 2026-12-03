from pathlib import Path
from collections import Counter
import os,subprocess,sys
programs=sys.argv[1:]
out={s:Counter() for s in programs}
script="n=0; trap '((++n))' CHLD; for ((i=0;i<24;i++)); do /usr/bin/true & done; wait; echo $n"
env={'PATH':'/usr/bin:/bin','LC_ALL':'C','HOME':'/tmp','TERM':'dumb'}
for i in range(int(os.getenv('CONTROL_RUNS','100'))):
 for s in (programs if i%2==0 else reversed(programs)):
  r=subprocess.run([s,'--noprofile','--norc','-c',script],capture_output=True,env=env,timeout=10)
  out[s][(r.returncode,r.stdout.strip(),r.stderr[:120])]+=1
 if i in (9,49,99):print(i+1,out,flush=True)
print(out)
