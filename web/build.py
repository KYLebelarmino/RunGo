# usage: python3 web/build.py living-sky-map.html core.wasm viewer.html
import sys,base64,os
src=open(sys.argv[1]).read()
add='<script id="wasm" type="text/plain">%s</script>\n'%base64.b64encode(open(sys.argv[2],'rb').read()).decode()
add+=open(os.path.join(os.path.dirname(__file__),'rust.js')).read()
i=src.rindex('</body>')
open(sys.argv[3],'w').write(src[:i]+add+src[i:])
