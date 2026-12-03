import os,pty,signal,sys,time,statistics,re,random
sys.path.insert(0,'tools')
from bench_io import read_until
def run(shell,n,kind,mode):
    r,w=os.pipe()
    rc = b'PS1="review$ "; HISTFILE=/dev/null; pick() { :; }; ' 
    if mode=='callback':
        rc += b'opts=($DATA); fill() { COMPREPLY=("\x24{opts[@]}"); }; complete -F fill pick\n'
    else:
        rc += b'complete ' + (b'-o nosort ' if mode=='nosort' else b'') + b'-W "$DATA" pick\n'
    os.write(w,rc); os.close(w); os.set_inheritable(r,True)
    words=['item-%07d'%i for i in range(n)]
    if kind=='dupes':
        words=['item-%07d'%(i%16) for i in range(n)];random.Random(1).shuffle(words);words.append('zother')
    if kind=='reverse':
        words.reverse(); words.append('zother')
    if kind=='shuffled':random.Random(1).shuffle(words)
    pid,fd=pty.fork()
    if pid==0:
        try:
            os.execve(shell,[shell,'--noprofile','--rcfile',f'/dev/fd/{r}'],{'HOME':'/var/empty','TERM':'xterm-256color','PATH':'/usr/bin:/bin','INPUTRC':'/dev/null','DATA':' '.join(words)})
        finally: os._exit(125)
    os.close(r)
    try:
        read_until(fd,b'review$ ',timeout=2)
        v=[]
        for turn in range(2):
            os.write(fd,b'pick item-')
            read_until(fd,b'pick item-',timeout=2)
            start=time.perf_counter_ns()
            os.write(fd,b'\t')
            out=read_until(fd,b'Tab to filter',timeout=2)
            v.append((time.perf_counter_ns()-start)/1e6)
            assert (words[0].encode() if mode=='nosort' else b'item-0000000') in out,out[-220:]
            os.write(fd,b'\x03')
            read_until(fd,b'review$ ',timeout=2)
        return v
    finally:
        os.kill(pid,signal.SIGKILL);os.waitpid(pid,0);os.close(fd)

if __name__=='__main__':
    import argparse
    parser=argparse.ArgumentParser()
    parser.add_argument('shells',nargs='+')
    parser.add_argument('--runs',type=int,default=5)
    parser.add_argument('--sizes',nargs='+',type=int,default=[2048,4096,8192])
    parser.add_argument('--shape',choices=['sorted','shuffled','reverse','dupes'],default='sorted')
    parser.add_argument('--mode',choices=['literal','nosort','callback'],default='literal')
    a=parser.parse_args()
    for n in a.sizes:
        data={s:[[],[]] for s in a.shells}
        for trial in range(a.runs):
            for s in list(data)[::1 if trial%2==0 else -1]:
                for vs,x in zip(data[s],run(s,n,a.shape,a.mode)):vs.append(round(x,3))
        print(a.shape,a.mode,n,data,flush=True)
