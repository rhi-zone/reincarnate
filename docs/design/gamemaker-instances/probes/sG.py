from probe import *
from sAic import ic
def c(i,s,o=None): return (i,lambda g,s=s: ic('instance_activate_all(); with(all) instance_destroy(); '+s)(g))
cs=[
c('d1','var t=C(1,obj_a); C(2,obj_a); C(3,obj_a); instance_deactivate_object(t); P(obj_a.x); obj_a.x*=2; with(obj_a) P(x); P(t.x); P(instance_number(obj_a));'),
c('d2','var t=C(1,obj_a); instance_deactivate_object(t); P(t.x); t.x=5; P(t.x); instance_activate_object(t); P(obj_a.x);'),
c('d4','var u=C(1,obj_b); var t=C(2,obj_a); var w=C(3,obj_a); with(t) instance_change(obj_b,true); P(obj_b.x); P(obj_a.x); P(t.object_index==obj_b); P(instance_number(obj_b)); with(obj_b) P(x);'),
]
r=sys.argv[1]
suite('G','=== object obj_a\n=== object obj_b\n',cs,[r])
