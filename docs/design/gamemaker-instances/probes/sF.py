from probe import *
from sAic import ic
def c(i,s,o=None): return (i,lambda g,s=s: ic('with(all) instance_destroy(); '+s)(g))
cs=[
c('mul','C(1,obj_a); C(2,obj_a); C(3,obj_a); obj_a.x*=2; with(obj_a) P(x);'),
c('mul.child','C(1,obj_c); C(2,obj_a); C(3,obj_a); obj_a.x*=2; with(obj_a) P(x);'),
c('read','C(1,obj_a); C(2,obj_a); C(3,obj_a); P(obj_a.x);'),
c('readwrite','C(1,obj_a); C(2,obj_a); C(3,obj_a); var q=obj_a.x; obj_a.x=q*2; with(obj_a) P(x);'),
c('uservar','C(1,obj_a); C(2,obj_a); C(3,obj_a); with(obj_a) k=x; obj_a.k*=2; with(obj_a) P(k); P(obj_a.k);'),
c('arr','C(1,obj_a); C(2,obj_a); with(obj_a) k[0]=x; obj_a.k[0]+=10; with(obj_a) P(k[0]); P(obj_a.k[0]);'),
c('destroyfirst','var t=C(1,obj_a); C(2,obj_a); C(3,obj_a); with(t) instance_destroy(); P(obj_a.x); obj_a.x*=2; with(obj_a) P(x);'),
]
r=sys.argv[1]
suite('F','=== object obj_a\n=== object obj_c obj_a\n',cs,[r])
