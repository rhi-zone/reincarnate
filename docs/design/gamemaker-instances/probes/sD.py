from probe import *
from sAic import ic
K='with(all) instance_destroy(); '
def c(i,s,o=None): return (i,lambda g,s=s: ic(K+s)(g) if o is None or o==g else None)
cases=[
c('own.read','C(1,obj_a); C(2,obj_a); with(obj_a) P(string(x)+":"+string(obj_a.x));'),
c('own.event','var u=C(1,obj_e); var v=C(2,obj_e); with(v) event_user(0); with(u) event_user(0); P(string(u.zz)+" "+string(v.zz));'),
c('own.child','var u=C(1,obj_f); var v=C(2,obj_f); var w=C(3,obj_e); with(v) event_user(0); P(string(u.zz)+" "+string(v.zz)+" "+string(w.zz));'),
c('with.destroyahead','C(1,obj_a); C(2,obj_a); C(3,obj_a); with(obj_a){ P(x); if(x==3) with(obj_a) if(x==2) instance_destroy(); }'),
c('with.deactahead','C(1,obj_a); C(2,obj_a); C(3,obj_a); with(obj_a){ P(x); if(x==3) with(obj_a) if(x==2) instance_deactivate_object(id); }'),
c('with.changeahead','C(1,obj_a); C(2,obj_a); C(3,obj_a); with(obj_a){ P(x); if(x==3) with(obj_a) if(x==2) instance_change(obj_b,false); }'),
c('with.changeself','C(1,obj_a); C(2,obj_a); with(obj_a){ instance_change(obj_b,false); P(x); }'),
c('dead.self','var t=C(1,obj_a); with(t){ foo=5; instance_destroy(); foo=6; P(foo); x=4; P(x); P(self.foo); P(instance_exists(id)); with(self) P("s"); P(object_index==obj_a);}'),
c('dead.self.other','var t=C(1,obj_a); var u=C(2,obj_b); with(t){ foo=5; instance_destroy(); with(u) { P(other.foo); other.foo=9;} P(foo); with(u) with(other) P("in"+string(foo)); }'),
c('obj.write.new','C(1,obj_a); C(2,obj_a); obj_a.nn=4; with(obj_a) P(nn);'),
c('obj.write.arr','C(1,obj_a); C(2,obj_a); with(obj_a) ar[0]=x; obj_a.ar[1]=5; with(obj_a) P(string(ar[0])+","+string(ar[1]));'),
c('obj.write.arrshare','C(1,obj_a); C(2,obj_a); var q; q[0]=1; obj_a.ar=q; obj_a.ar[0]=7; P(q[0]); with(obj_a) P(ar[0]); obj_a.ar[0]+=1; with(obj_a) P(ar[0]);'),
c('obj.compound.diff','C(1,obj_a); C(2,obj_a); C(3,obj_a); obj_a.x*=2; with(obj_a) P(x);'),
c('deact.first','var t=C(1,obj_a); C(2,obj_a); instance_deactivate_object(t); P(obj_a.x); P(instance_find(obj_a,0).x); instance_activate_all(); P(obj_a.x);'),
c('change.order','var t=C(1,obj_b); C(2,obj_a); with(t) instance_change(obj_a,false); P(obj_a.x); P(instance_find(obj_a,0).x); with(obj_a) P(x);'),
c('change.first','var t=C(1,obj_a); C(2,obj_a); with(t){ instance_change(obj_b,false); instance_change(obj_a,false);} P(obj_a.x); with(obj_a) P(x);'),
c('other.room','P(other.x); P("ok"); '),
c('with.break','C(1,obj_a); C(2,obj_a); var n; n=0; with(obj_a){ n+=1; break; } P(n); with(obj_a){ n+=10; continue; n+=100; } P(n);'),
c('eval.once','C(1,obj_a); C(2,obj_a); global.n=0; var t=C(3,obj_b); global.t=t; with(global.t){ global.t=noone; P(x); }'),
c('create.other','with(C(8,obj_b)) { var q=C(9,obj_g); P(q.oo); P(q.ss);}'),
c('destroy.other','var q=C(9,obj_g); with(C(8,obj_b)) with(q) instance_destroy(); P(global.d);'),
c('destroy.idarg','var q=C(9,obj_g); with(C(8,obj_b)) instance_destroy(q); P(global.d);',True),
c('oi.varinit','var q=C(9,obj_g); P(q.sprite_index); q.sprite_index=noone; P(q.sprite_index);'),
]
pre='''=== object obj_a
=== object obj_b
=== object obj_e
=== object obj_f obj_e
=== object obj_g
=== event obj_e Other 10
zz=0; obj_e.zz=x*10; P(string(x)+" reads "+string(obj_e.x));
=== event obj_e Create
zz=-1;
=== event obj_g Create
oo=other.x; ss=x;
=== event obj_g Destroy
global.d=string(x)+" other "+string(other.x);
'''
suite('D',lambda g: ic(pre)(g),cases,sys.argv[1:2])
