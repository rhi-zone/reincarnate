from probe import *
suite('B','=== object obj_a\n',[('a','show_debug_message(typeof(instance_create_depth(0,0,0,obj_a))); show_debug_message(instance_create_depth(0,0,0,obj_a));'),('b','var t; t=instance_create_depth(0,0,0,obj_a); show_debug_message(typeof(t));show_debug_message(typeof(ds_list_create()));show_debug_message(typeof(t.id));')],sys.argv[1:])
