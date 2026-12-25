import subprocess,os,re,sys,time,shutil,itertools
D=os.path.dirname(os.path.abspath(__file__)); DN='/nix/store/apdziwwfh6a94274ccnx2d4akjmk10gk-dotnet-sdk-wrapped-11.0.100/bin/dotnet'
R={'bc15':('bc15-1.0.0.1255','wine',(15,1,0,0,1255)),'bc16':('bc16-1.0.0.1539','linux',(16,1,0,0,1539)),
'2022.9':('bc17-2022.9','wine',(17,2022,9,0,0)),'2023.8':('bc17-2023.8','wine',(17,2023,8,0,0)),'2024.4':('bc17-2024.4','wine',(17,2024,4,0,0)),
'2024.11':('bc17-2024.11','wine',(17,2024,11,0,0)),'2024.13':('bc17-2024.13','wine',(17,2024,13,0,0)),'2024.14':('bc17-2024.14-abyssmanager','wine',(17,2024,14,0,0))}
env0=dict(os.environ,DOTNET_CLI_HOME=D+'/dn',DISPLAY=':77',WINEPREFIX=D+'/run/prefix',WINEDLLOVERRIDES='mscoree,mshtml=',TMPDIR=D+'/tmp'); env0.pop('WAYLAND_DISPLAY',None)
N=itertools.count()
def scoped(cmd,**k):
    u=f'instprobe-{os.getpid()}-{next(N)}'
    return u,subprocess.Popen(['systemd-run','--user','--scope','-q','--unit='+u,'-p','MemoryMax=3G','-p','MemorySwapMax=0','-p','TasksMax=2000','--','timeout','-s','KILL','300']+cmd,**k)
def kill(u): subprocess.run(['systemctl','--user','kill','-s','KILL',u+'.scope'],stderr=subprocess.DEVNULL)
def compile(gml,out,v,dis=False):
    p=subprocess.run([DN,D+'/gmlc/bin2/gmlc.dll',gml,out]+[str(x) for x in v]+(['1'] if dis else []),env=env0,capture_output=True,text=True)
    if p.returncode: raise SystemExit(p.stdout[-3000:]+p.stderr[-3000:])
    return p.stdout
def run(rid,win,trace=False):
    d,h,v=R[rid]; env0['WINEPREFIX']=f'{D}/run/pfx-{rid}'; out=f'{D}/run/{rid}.stdout'; f=open(out,'wb'); e=dict(env0); err=subprocess.DEVNULL
    if h=='wine':
        dd=f'{D}/run/{d}'; shutil.copy(win,dd+'/probe.win'); open(dd+'/options.ini','w').write('[Windows]\nSleepMargin=10\n')
        e['WINEDEBUG']='+relay' if trace else '-all'; cmd=['wine','runner.exe','-game','Z:'+(dd+'/probe.win').replace('/','\\')]
        if trace: err=open(f'{D}/run/{rid}.relay','wb')
        if trace: cmd=['bash','-c','"$@" 2> >(grep -a --line-buffered -E "Call user32.(SetDlgItemText|MessageBox)" >&2)','x']+cmd
    else:
        dd=f'{D}/run/linux/{d}'; shutil.copy(win,dd+'/game.unx')
        cmd=['strace','-f','-s','4000','-e','trace=writev','-o',f'{D}/run/{rid}.strace',dd+'/runner'] if trace else ['script','-qfec',dd+'/runner','/dev/null']
    u,p=scoped(cmd,cwd=dd,env=e,stdout=f,stderr=err,stdin=subprocess.DEVNULL)
    t0=time.time(); last=0; lt=t0; why=None
    while p.poll() is None:
        n=os.path.getsize(out)
        if n!=last: last=n; lt=time.time()
        st=b'[[' in open(out,'rb').read()
        if time.time()-t0>240 or (st and time.time()-lt>6) or (not st and time.time()-lt>40): why='killed'; kill(u); p.kill(); p.wait(); break
        time.sleep(.1)
    kill(u)
    if h=='wine': subprocess.run(['wineserver','-k'],env=e)
    txt=open(out,'rb').read().decode('utf8','replace').replace('\r',''); dlg=''
    if trace:
        raw=open(f'{D}/run/{rid}.'+('relay' if h=='wine' else 'strace'),'rb').read().decode('latin1')
        if h=='wine': dlg=' '.join(x.replace('\\r\\n',' / ') for x in re.findall(r'L"((?:[^"\\]|\\.)*)"',raw) if 'rror' in x or 'FATAL' in x)
        else:
            for l in raw.splitlines():
                if 'ERROR in' in l or 'FATAL' in l:
                    dlg+=' '.join(w for w in re.findall(r'[ -~]{4,}',re.sub(r'\\\d{1,3}|\\[a-z]','\n',l.split('iov_base="',1)[-1])) if '___' not in w and '###' not in w)
    return txt,why,dlg[:900]
def build(pre,cases,gms2,extra=''):
    b=[]
    for i,c in cases:
        b.append(f'show_debug_message("[[{i}]]");')
        b.append(('try {\n'+c+'\n} catch (_e) { show_debug_message("ERR: " + string(_e.message)); }') if gms2 else c)
        b.append(f'show_debug_message("[[/{i}]]");')
    b.append('show_debug_message("[[END]]"); game_end();')
    return pre+'\n=== room\n'+'\n'.join(b)+'\n'
def suite(name,pre,cases,rids,trace=True):
    """pre: function(gms2)->str; cases: list (id, code or fn(gms2)->code or None)"""
    res={}
    for rid in rids:
        v=R[rid][2]; g=v[0]>=17
        cs=[(i,(c(g) if callable(c) else c)) for i,c in cases]; cs=[c for c in cs if c[1] is not None]
        res[rid]={}
        rest=cs
        while rest:
            gm=f'{D}/run/{name}.{rid}.gml'; win=gm[:-4]+'.win'
            open(gm,'w').write(build(pre(g) if callable(pre) else pre,rest,g)); compile(gm,win,v)
            t,why,_=run(rid,win); n=0; stop=False
            for i,c in rest:
                m=re.search(r'\[\[%s\]\]\n(.*?)\[\[/%s\]\]'%(re.escape(i),re.escape(i)),t,re.S)
                if m: res[rid][i]=' | '.join(m[1].split('\n')[:-1]); n+=1; continue
                k=t.find(f'[[{i}]]'); so=' | '.join(t[k:].split('\n')[1:]).strip() if k>=0 else 'NOSTART'
                dl=''
                if trace and k>=0:
                    open(gm,'w').write(build(pre(g) if callable(pre) else pre,[(i,c)],g)); compile(gm,win,v); dl=run(rid,win,True)[2]
                res[rid][i]=f'{so} STOP {why} {dl}'; n+=1; stop=True; break
            rest=rest[n:] if stop else []
    w=open(f'{D}/run/{name}.{rids[0]}.results.txt','w')
    for i,_ in cases:
        by={}
        for rid in rids: by.setdefault(res[rid].get(i,'-'),[]).append(rid)
        for o,rs in by.items():
            l=f'{i}\t{"ALL" if len(rs)==len(rids) else ",".join(rs)}\t{o}'; print(l); w.write(l+'\n')
    return res
