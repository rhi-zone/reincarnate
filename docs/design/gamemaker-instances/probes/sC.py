from probe import *
from sAic import ic
def prog(g):
    E=(lambda s:'try { '+s+' } catch(_e){ P("ERR: "+_e.message); }') if g else (lambda s:'')
    cr='P(string(argument0));'
    src='''=== object obj_a
=== object obj_child obj_a
=== object obj_ctl
=== object obj_late
=== event obj_a Create
foo=7; P("a.create self="+string(x)+" other="+string(other.x));
=== event obj_a Destroy
P("a.destroy self="+string(x)+" other="+string(other.x)+" exists="+string(instance_exists(id))+" n="+string(instance_number(obj_a)));
=== event obj_child Create
P("child.create"); event_inherited(); P("child.create after foo="+string(foo));
=== event obj_child Destroy
P("child.destroy"); 
=== event obj_a Step
P("a.step x="+string(x)); if (x==21) with(obj_a) if (x==22) instance_destroy();
=== event obj_late Step
P("late.step");
'''
    if g: src+='=== event obj_a CleanUp\nP("a.cleanup x="+string(x)+" foo="+string(foo));\n'
    src+='''=== event obj_ctl Create
f=0;
=== event obj_ctl Step
f+=1; P("-- ctl.step "+string(f));
if (f==1) { t=C(5,obj_a); with(t) instance_destroy(); P("after destroy "+string(instance_exists(t))+""); %s P("n="+string(instance_number(obj_a))); u=C(6,obj_child); with(u) instance_destroy(); C(9,obj_late); }
if (f==2) { P("next step"); %s %s %s P("bool "+string(instance_exists(t))); P(t==t); with(t) P("visited"); C(21,obj_a); C(22,obj_a); C(23,obj_a); }
if (f==4) { with(obj_a) instance_destroy(); global.k=C(30,obj_a); instance_deactivate_object(global.k); P("deact exists "+string(instance_exists(global.k))); %s with(global.k) P("visited deact"); P(instance_number(obj_a)); }
if (f==5) { P("deact next"); %s with(global.k) P("visited deact"); instance_activate_object(global.k); P("act exists "+string(instance_exists(global.k))); P(global.k.foo); }
if (f==6) { with(global.k) { instance_change(obj_child,false); P(object_get_name(object_index)); P(foo); instance_change(obj_child,true);} P(object_get_name(global.k.object_index)); P(global.k.foo); }
if (f==7) { global.restarted=1; room_restart(); P("after room_restart call "+string(global.k.foo)); }
=== event obj_ctl Step 2
if (f==1) { P("end step exists="+string(instance_exists(t))); %s }
'''%(E('P(t.foo);'),E('P(t.foo);'),E('t.foo=1; P("write ok");'),E('t.foo+=1; P("rmw ok");'),E('P(global.k.foo);'),E('P(global.k.foo);'),E('P(t.foo);'))
    room='''=== room
if (!variable_global_exists("restarted")) { P("[[x]]"); C(100,obj_ctl); C(50,obj_ctl).f=100; }
else { P("restarted: exists="+string(instance_exists(global.k))+" n="+string(instance_number(obj_a))); %s P("[[END]]"); game_end(); }
'''%E('P(global.k.foo);')
    if not g: room=room.replace('C(50,obj_ctl).f=100;','')
    s=ic(src+room)(g)
    return s
for r in sys.argv[1:]:
    v=R[r][2]; f=f'{D}/run/C.{r}'; open(f+'.gml','w').write(prog(v[0]>=17)); compile(f+'.gml',f+'.win',v)
    t,w,_=run(r,f+'.win'); o=t[t.find('[[x]]'):]; o=o[:o.find('[[END]]')+8] if '[[END]]' in o else o
    print('=====',r,w,len(t)); o=o if o.strip() else t[-600:]; print(o[:5000])
