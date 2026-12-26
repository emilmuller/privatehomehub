"""python3 mkhub.py BINARY...: puts programs and the libraries that Debian on unkernel lacks into images/hub.erofs"""
import os,re,shutil,subprocess,sys
T=os.environ['TRIAL']  # the work folder
R='/opt/arm64/root'; out=T+'/hubroot'
dirs=[R+d for d in ('/usr/lib/aarch64-linux-gnu','/lib/aarch64-linux-gnu')]
# what the image of the distribution brings itself
has=set(open(T+'/guest-libs.txt').read().split())
os.makedirs(out+'/lib',exist_ok=True)
def needed(f):
    t=subprocess.run(['readelf','-d',f],capture_output=True,text=True).stdout
    return re.findall(r'\(NEEDED\).*\[(.+?)\]',t)
def find(n):
    for d in dirs:
        if os.path.exists(f'{d}/{n}'): return os.path.realpath(f'{d}/{n}')
seen=set(); todo=[]
for b in sys.argv[1:]:
    shutil.copy(b,out); todo+=needed(b)
# opened by name at run time
todo+=['libxkbcommon.so.0','libxkbcommon-x11.so.0','libwayland-client.so.0','libwayland-egl.so.1','libwayland-cursor.so.0','libvulkan.so.1']
while todo:
    n=todo.pop()
    if n in seen: continue
    seen.add(n)
    if n in has: continue
    f=find(n)
    if not f: print('missing',n); continue
    shutil.copy(f,f'{out}/lib/{n}'); todo+=needed(f)
print(sorted(os.listdir(out+'/lib')))
img=T+'/page/images/hub.erofs'
if os.path.exists(img): os.remove(img)
subprocess.run(['mkfs.erofs','-zlz4hc','-C65536',img,out],check=True,stdout=subprocess.DEVNULL)
print(os.path.getsize(img))
