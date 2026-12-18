import math, random
random.seed(11)
W, H, CX = 70, 50, 35
ch=[[' ']*W for _ in range(H)]; col=[['']*W for _ in range(H)]; own=[[-1]*W for _ in range(H)]
def put(x,y,c,k='',o=None):
    if 0<=x<W and 0<=y<H:
        ch[y][x]=c; col[y][x]=k
        if o is not None: own[y][x]=o
def text(x,y,s,k=''):
    for i,c in enumerate(s):
        if c!=' ': put(x+i,y,c,k)
L=(-0.65,0.30,0.70)
def shade(u,sl):
    nz=math.sqrt(max(0,1-u*u)); n=(u*math.cos(sl),-math.sin(sl),nz*math.cos(sl))
    return max(0,n[0]*L[0]+n[1]*L[1]+n[2]*L[2])
BANDS=[("@#W#","h"),("%&%8","l"),("=*+x","m"),(";:;v","d2"),(".,.'","d3")]
def foliage(b,x,y):
    i=min(4,int((1-b)*5.0)); s,k=BANDS[i]
    return s[(x+2*y)%len(s)],k
for y in range(37,43):
    for d in range(-3,4):
        b=shade(d/3,0)+0.15
        put(CX+d,y,'#' if b>.75 else '%' if b>.55 else '|' if b>.35 else ':','trunk')
tiers=[(22,34,24,3),(15,26,18,3),(9,18,12,2),(4,11,7,2)]
for ti,(y0,y1,hw,e) in enumerate(tiers):
    sl=math.atan2(hw,(y1-y0))*0.5
    mask=set()
    def edge(y): return hw*min(1,(y-y0)/(y1-y0))
    for y in range(y0,y1+e+1):
        for d in range(-hw,hw+1):
            u=d/hw; bulge=e*math.sqrt(max(0,1-u*u))
            if abs(d)<=edge(y)+0.5 and y<=y1+bulge+0.01: mask.add((d,y))
    for (d,y) in mask:
        u=d/hw
        b=shade(u,sl)*(0.8 if y>y1-1 else 1.0)+random.uniform(-.04,.04)
        c,k=foliage(max(0,min(.99,b)),CX+d,y); put(CX+d,y,c,k,ti)
    for y in range(y0+1,y1+1):
        w=int(round(edge(y)))
        if w>=1: put(CX-w,y,'/','edgeL',ti); put(CX+w,y,'\\','edgeR',ti)
    for d in range(-hw,hw+1):
        u=d/hw; yb=y1+int(round(e*math.sqrt(max(0,1-u*u))))
        put(CX+d,yb,'wvWV'[(d+hw)%4],'lipL' if d<0 else 'lipR',ti)
        for dy in (1,2):
            y=yb+dy;x=CX+d
            if 0<=y<H and 0<=own[y][x]<ti: put(x,y,'.,' [(x+y)%2] if dy==1 else "'",'shadow',own[y][x])
    sy=y0+int((y1-y0)*0.5); sag=3; sw=int(hw*0.8)
    prev=None
    for d in range(-sw,sw+1):
        u=d/sw; y=sy+int(round(sag*(1-u*u)))
        if (d,y) in mask:
            sl2=(y-prev) if prev is not None else 0; prev=y
            c='\\' if sl2>0 else '/' if sl2<0 else '~'
            put(CX+d,y,c if c!='~' else '=~'[d%2],'tinsel',ti)
            if (d+sw)%6==3: put(CX+d,y+1,'o',['lR','lY','lB','lG'][((d+sw)//6)%4],ti)
    k=0
    for y in range(y0+3,y1+1,4):
        wy=edge(y)
        if wy<5: continue
        n=int(wy//7)
        for j in range(-n,n+1):
            d=int(j*(wy-3)/max(1,n))+((y//4+ti)%2)*3-1
            if abs(d)>wy-3: continue
            kc=['bR','bY','bB','bS','bG'][k%5]; k+=1
            if (k+ti)%3==0 and ti>0:
                text(CX+d-1,y-1,'.-.',kc); text(CX+d-2,y,'(',kc); put(CX+d-1,y,'°','hi'); put(CX+d,y,' ',kc);put(CX+d+1,y,' ',kc); put(CX+d+2,y,')',kc+'d'); text(CX+d-1,y+1,"`-'",kc+'d')
            else:
                put(CX+d-1,y,'(',kc); put(CX+d,y,'°','hi'); put(CX+d+1,y,')',kc+'d')
star=["      .      ","     /|\\     ","  ---<*>---  ","     \\|/     "]
for j,r in enumerate(star): text(CX-6,j-0,r,'star')
text(CX-2,0,"'",'spark')
for x in range(W): put(x,43,'~_-.~'[x%5],'snow'); put(x,44,'.,~ _'[ (x*3)%5],'snowd')
def sprite(x,y,rows,k,dk):
    for j,r in enumerate(rows):
        for i,c in enumerate(r):
            if c==' ': continue
            put(x+i,y+j,c,dk if c in '#%' else k)
box1=[ "   _(@)_    ","  /__+__/|  "," |  [+]  |# "," |======|% "," |__[+]__|# "," '------'  "]
box2=[ "  .-.  "," /_+_/| ","|=+=+=|#","|_+_+_|%"]
box3=[ "    _(@)_     ","   /__+__/|   ","  |       |#  ","  |=======|%  ","  |_______|#  ","  '-------'   "]
sprite(5,38,box1,'gR','gRd'); sprite(19,40,box2,'gB','gBd'); sprite(49,37,box3,'gG','gGd')
sprite(62,40,["  _  ","/_+_|"," |+|# "],'gY','gYd')
for _ in range(55):
    x=random.randint(0,W-1);y=random.randint(0,H-1)
    if ch[y][x]==' ': put(x,y,random.choice("*.+'."),'flake')
ANSI={'d3':'38;5;22','d2':'38;5;28','m':'38;5;34','l':'38;5;70','h':'38;5;120','edgeL':'38;5;157','edgeR':'38;5;22','lipL':'38;5;34','lipR':'38;5;22','shadow':'38;5;235','trunk':'38;5;94','tinsel':'1;38;5;220','lR':'1;38;5;196','lY':'1;38;5;226','lB':'1;38;5;45','lG':'1;38;5;82','bR':'38;5;196','bRd':'38;5;88','bY':'38;5;220','bYd':'38;5;136','bB':'38;5;33','bBd':'38;5;18','bS':'38;5;252','bSd':'38;5;244','bG':'38;5;208','bGd':'38;5;130','hi':'1;38;5;231','star':'1;38;5;226','spark':'1;38;5;231','snow':'38;5;255','snowd':'38;5;245','flake':'38;5;250','gR':'38;5;160','gRd':'38;5;88','gB':'38;5;39','gBd':'38;5;18','gG':'38;5;34','gGd':'38;5;22','gY':'38;5;220','gYd':'38;5;136'}
