"""Makes ref.json and the pictures for the test in reference.rs, using the original code.

Put these into the folder this runs in, and point PYTHONPATH at https://github.com/google-research/big_vision:
- siglip2_b16_256.npz and gemma_tokenizer.model, from the addresses in lib.rs
- caffeine.jpg, fried_fish.jpeg, cow_beach2.jpg, authors.jpg and robosign.jpg from
  https://storage.googleapis.com/big_vision/siglip/

For the large model, use siglip2_so400m16_256.npz, So400m/16, So400m and 1152 below, and set HUB_TEST_LARGE.

Needs: pip install numpy "jax[cpu]" flax sentencepiece einops ml_collections pillow scipy
"""
import sys,json,types,importlib.machinery
import numpy as np, jax, jax.numpy as jnp, sentencepiece as spm
from PIL import Image
class M(types.ModuleType):
    def __getattr__(s,n):
        if n.startswith('__'): raise AttributeError(n)
        return M(n)
    def __call__(s,*a,**k): return s
for n in ['tensorflow','tensorflow.io','tensorflow.io.gfile','tensorflow_probability','tensorstore']:
    try: __import__(n)
    except ImportError: m=M(n); m.__path__=[]; m.__spec__=importlib.machinery.ModuleSpec(n,None); sys.modules[n]=m
import big_vision.models.vit as vit, big_vision.models.proj.image_text.text_transformer as tt
z=np.load('siglip2_b16_256.npz')
def tree(p):
    r={}
    for k in z.files:
        if k.startswith(p):
            d=r; *a,b=k[len(p):].split('/')
            for x in a: d=d.setdefault(x,{})
            d[b]=z[k]
    return r
n=lambda x:x/np.linalg.norm(x,axis=1,keepdims=True)
names=['caffeine.jpg','fried_fish.jpeg','cow_beach2.jpg','authors.jpg','robosign.jpg']
ims=[]
for f in names:
    i=Image.open(f).convert('RGB').resize((256,256),Image.BILINEAR); i.save(f.split('.')[0]+'.png'); ims.append(np.asarray(i)/127.5-1)
zi=n(np.asarray(vit.Model(None,pool_type='map',scan=True,variant='B/16').apply({'params':tree('params/img/')},np.array(ims,np.float32))[0]))
sp=spm.SentencePieceProcessor('gemma_tokenizer.model')
texts=['Cow on the beach','two cups of coffee','en ko på stranden','fried fish','eine Gruppe von Menschen','a robot','炎热天气里一杯冷饮的照片','  double  spaces\tand Tab 🐄\n2024','פרה על החוף','<eos> x </s>', "Müller's café ﬁne ÅÄÖ", 'word '*80, '']
toks=[]
for t in texts:
    i=sp.encode(t.lower())+[1]; i=i[:63]+[1] if len(i)>=64 else i+[0]*(64-len(i)); toks.append(i)
zt=n(np.asarray(tt.Model(768,scan=True,variant='B',vocab_size=256000).apply({'params':tree('params/txt/')},np.array(toks,np.int32))[0]))
print(np.round(zi@zt.T,3)); print('t',np.exp(z['params/t']),z['params/b'])
json.dump(dict(images=[f.split('.')[0] for f in names],texts=texts,tokens=toks,zi=zi.tolist(),zt=zt.tolist()),open('ref.json','w'))
