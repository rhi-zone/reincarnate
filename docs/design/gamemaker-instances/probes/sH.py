from probe import *
from sAic import ic
def c(i,s,o=None): return (i,lambda g,s=s: ic('instance_activate_all(); with(all) instance_destroy(); '+s)(g) if o is None or o==g else None)
cs=[
c('ahead','C(1,obj_a); C(2,obj_a); C(3,obj_a); with(obj_a){ P(string(x)+" ex="+string(instance_exists(id))); if(x==3) with(obj_a) if(x==2) instance_destroy(); }'),
c('ahead.all','C(1,obj_a); C(2,obj_b); C(3,obj_a); with(all){ P(string(x)+" ex="+string(instance_exists(id))); if(x==3) with(obj_b) instance_destroy(); }'),
c('double','C(1,obj_d); C(2,obj_d); global.n=0; with(obj_d){ P("v"+string(x)); if (x==2) with(obj_d) instance_destroy(); instance_destroy(); } P(global.n);'),
c('twice','var t=C(1,obj_d); global.n=0; with(t) { instance_destroy(); instance_destroy(); } P(global.n);'),
c('indestroy','var t=C(1,obj_k); global.t=t; with(t) instance_destroy(); P("done");'),
c('inst.eq','var t=C(1,obj_a); var u=C(2,obj_a); P(t==u); P(t<u); with(t) P(id<u); P(max(real(t),real(u))==u);'),
c('all.empty','var n; n=0; with(all) n+=1; P(n); var t; t=C(1,obj_a); with(t) t=C(5,obj_b); P(t.x);'),
c('exit','C(1,obj_x); with(obj_x) event_user(0); P("back");'),
c('var.self','var t=C(1,obj_a); with(t) { q=id; } P(t.q==t); with(t) instance_destroy(); P(t==t); P(string(t)!="");'),
c('self.id','var t=C(1,obj_a); var s; with(t) s=self; P(s.id==t); s.x=3; P(t.x); P(s==s); var r; with(t) r=self; P(r==s); P(real(s.id)==real(t));',True),
]
r=sys.argv[1]
suite('H',lambda g:ic('''=== object obj_a
=== object obj_b
=== object obj_d
=== object obj_k
=== object obj_x
=== event obj_d Destroy
global.n+=1;
=== event obj_k Destroy
P("in destroy "+string(global.t.x)+" "+string(instance_exists(global.t))); global.t.x=6; P(x);
=== event obj_x Other 10
with(obj_x) { P("a"); exit; } P("not reached");
''')(g),cs,[r])
