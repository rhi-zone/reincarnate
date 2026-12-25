import re
def ic(c): # C(x,obj)
    return lambda g: re.sub(r'\bC\(([^,()]+),\s*([^,()]+)\)', (r'instance_create_depth(\1,0,0,\2)' if g else r'instance_create(\1,0,\2)'), re.sub(r'\bP\(', 'show_debug_message(', re.sub(r'\bT\(','typeof(' if g else 'is_real(',c)))
