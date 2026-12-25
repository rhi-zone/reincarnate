from probe import *
from sAic import ic
LIB='''global.o="";
function Base(q) constructor { global.o+="B"; ka=q; static sv=1; static m=function(){ return "Bm"+string(ka); }; static n=function(){ return "Bn"; }; }
function Kid(q) : Base(q+1) constructor { global.o+="K"; static m=function(){ return "Km"+string(ka); }; }
function Own() constructor { o=other; x2=other.x; }
'''
K='with(all) instance_destroy(); '
def c(i,s): return (i,lambda g,s=s: ic(K+(LIB if i=='inherit' else '')+s)(g))
cases=[
c('new','var F=function(q) constructor { a=q; static s=5; static m=function(){ return a*2; } }; var v=new F(3); P(v.a); P(v.s); P(v.m()); P(typeof(v)); P(instanceof(v)); P(string(v)); P(is_struct(v)); P(v==v); var w=new F(3); P(v==w); P(instance_exists(v));'),
c('inherit','global.o=""; var v=new Kid(4); P(global.o); P(v.m()); P(v.n()); P(v.ka); P(instanceof(v)); v.sv=9; var w=new Kid(5); P(w.sv); P(v.sv); P(Base.sv); P(string(v)); P(is_instanceof(v,Base));'),
c('static.write','global.o=""; var w=new Kid(5); Base.sv=77; P(w.sv);'),
c('ctor.dead','var i=C(1,obj_a); var h; with(i) h=new Own(); P(h.o==i); P(h.o.x); with(i) instance_destroy(); P(h.x2); P(h.o.x);'),
c('missing','var s={a:1}; P(s.b);'),
c('missing.get','var s={a:1}; P(variable_struct_get(s,"b")); P(variable_struct_exists(s,"b")); s.b=3; P(variable_struct_get(s,"b"));'),
c('struct.arith','var s={a:1}; P(s+1);'),
c('struct.lt','var s={a:1}; P(s<1);'),
c('struct.eq','var s={a:1}; P(s==noone); P(s==1); P(s==undefined); var i=C(1,obj_a); P(s==i); P(i==s);'),
c('struct.truth','var s={a:1}; if (s) P("T"); else P("F");'),
c('with.struct','var s={zf:1}; var n=0; with(s){ zf+=1; n+=1; P(zf); P(other.x);} P(n);'),
c('with.struct.break','var s={zf:1}; with(s){ if (zf==1) break; P("no"); } P("done");'),
c('other.method','var i=C(1,obj_a); var s={x:50, m:function(){ return string(x)+"/"+string(other.x);} }; with(i) P(s.m());'),
c('method.bind','var i=C(1,obj_a); var j=C(2,obj_a);  var ff; with(i) ff=function(){ return x; }; P(ff()); j.fz=ff; P(j.fz()); with(j) P(ff()); P(method_get_self(ff)==i); P(typeof(method_get_self(ff)));'),
c('method.inst','var i=C(1,obj_a); with(i) g=function(){ return string(x)+"/"+string(other.x);}; var j=C(2,obj_a); with(j) P(i.g()); P(typeof(i.g));'),
c('method.dead','var i=C(1,obj_a); with(i){ foo=4; f=function(){ return foo; }; } var h; with(i) h=f; with(i) instance_destroy(); P(h());'),
c('self.in.struct','var s={m:function(){ return self; }}; P(s.m()==s); P(typeof(s.m()));'),
c('self.store.inst','var i=C(1,obj_a); var a; with(i) a=self; P(a==i); P(i==a); P(typeof(a)); P(is_struct(a)); P(a.x); P(a.id==i); P(instance_exists(a)); with(a) P("in "+string(x)); with(i) instance_destroy(); P(instance_exists(a)); P(a==i); P(a.x);'),
c('undefined.with','with(undefined) P("in"); P("after");'),
c('weak','var i=C(1,obj_a); P(is_struct(i)); P(is_real(i)); P(is_numeric(i)); P(is_handle(i));'),
c('ref.num','var i=C(1,obj_a); P(real(i)==i); P(i==real(i)); P(typeof(real(i))); var n=real(i); P(n.x); with(n) P(x); P(instance_exists(n));'),
c('ref.ops.sub','var i=C(1,obj_a); P(i-1);'),
c('ref.ops.mul','var i=C(1,obj_a); P(i*2);'),
c('ref.ops.neg','var i=C(1,obj_a); P(-i);'),
c('ref.ops.mod','var i=C(1,obj_a); P(i mod 2);'),
c('ref.ops.div','var i=C(1,obj_a); P(i/2);'),
c('ref.ops.idiv','var i=C(1,obj_a); P(i div 2);'),
c('ref.ops.and','var i=C(1,obj_a); P(i & 1);'),
c('ref.ops.not','var i=C(1,obj_a); P(!i); if(i) P("T"); P(i && 1); P(i || 0);'),
c('ref.ops.radd','var i=C(1,obj_a); P(1+i);'),
c('ref.ops.lt','var i=C(1,obj_a); P(i<200000); P(i>0); P(200000>i); P(i>=i);'),
c('ref.inc','var i=C(1,obj_a); i++; P(i);'),
c('ref.addassign','var i=C(1,obj_a); i+=1; P(i);'),
c('ref.stradd','var i=C(1,obj_a); P("n"+i);'),
c('ref.index','var i=C(1,obj_a); var a=[1,2]; P(a[i]);'),
c('ref.fn','var i=C(1,obj_a); P(max(i,1)); P(abs(i)); P(floor(i)); P(sign(i));'),
c('ref.dslist','var i=C(1,obj_a); var l=ds_list_create(); ds_list_add(l,i); P(typeof(ds_list_find_value(l,0))); P(ds_list_find_value(l,0)==i); P(ds_list_find_index(l,i));'),
c('ref.dsmap','var i=C(1,obj_a); var l=ds_map_create(); l[?i]=4; P(l[?i]); P(l[?real(i)]);'),
c('ref.dsgrid','var i=C(1,obj_a); var l=ds_grid_create(2,2); l[#0,0]=i; P(typeof(l[#0,0])); P(l[#0,0]==i);'),
c('ref.json','var i=C(1,obj_a); P(json_stringify({q:i}));'),
c('ref.array','var i=C(1,obj_a); P([i]); P({q:i});'),
c('asset.arith','P(obj_a+1); P(typeof(obj_a)); var q=obj_a; P(q+1);'),
c('oi.kinds','var i=C(1,obj_child); P(i.object_index==obj_child); P(typeof(i.object_index)); P(object_is_ancestor(i.object_index,obj_a)); P(object_get_parent(obj_child)); P(typeof(object_get_parent(obj_child)));'),
c('instvar.unset','var i=C(1,obj_a); P(variable_instance_get(i,"zz"));'),
c('id.write','var i=C(1,obj_a); i.id=5; P(i.id);'),
]
suite('S',lambda g:'''=== object obj_a
=== object obj_child obj_a
''',[c for c in cases if len(sys.argv)<3 or c[0] in sys.argv[2:]],sys.argv[1:2])
