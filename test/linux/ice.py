"""Private IceWM session. Run with the test rig and the unpacked desktop release."""
import ctypes, os, pathlib, subprocess, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import window as w
from checks import files, inbox, terminal

class Ice(w.Screen):
    def __init__(self):
        super().__init__(2560, 1600)
        self.offset = (0, 0)
        self.wm = subprocess.Popen(['icewm'], env={**self.env(), 'PATH':'/usr/bin:/bin', 'HOME':str(self.tmp), 'LC_ALL':'C.UTF-8'})
        time.sleep(1)
        assert self.wm.poll() is None

    def windows(self):
        return [(n, self.text(n,b'_NET_WM_NAME'), self.text(n,b'WM_CLASS').replace(chr(0),' ').strip())
                for n in self.numbers(self.root.value,b'_NET_CLIENT_LIST') if '-blood' in self.text(n,b'WM_CLASS')]

    def focus(self, win):
        super().focus(win)
        x,y,c = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
        assert self.X.XTranslateCoordinates(self.d,ctypes.c_ulong(win),self.root,0,0,ctypes.byref(x),ctypes.byref(y),ctypes.byref(c))
        self.offset = x.value,y.value

    def move(self,x,y):
        super().move(x+self.offset[0],y+self.offset[1])

    def end(self):
        self.wm.terminate()
        self.wm.wait(timeout=5)
        super().end()

def tour(screen, rig, theme):
    p = w.Windowed(screen, rig, name=theme, light=theme=='light')
    def snap(name):
        time.sleep(.65)
        screen.picture(w.TOP / f'.tmp/shots/{theme}-{name}.png')
        print(theme,name,flush=True)
    try:
        win = w.entry(p,'baude-blood')
        p.see('Water the seedlings',s=25)
        screen.focus(win[0])
        snap('list')
        p.go_to('Ten thousand turns')
        p.press(p.box)
        screen.board('中文 日本語  العربية  🌷 🍊 😄')
        screen.key('ctrl+v')
        p.until(lambda f:f.field and '🍊' in f.field.value,'unicode paste',6)
        snap('chat')
        x,y = screen.offset
        r = p.box.rect
        crop = f"{int(r.w)}x{int(r.h)}+{x+int(r.x)}+{y+int(r.y)}"
        raw = subprocess.check_output(['magick', w.TOP/f'.tmp/shots/{theme}-chat.png',
                                       '-crop',crop,'+repage','-depth','8','rgb:-'])
        yellow = sum(red > 185 and green > 100 and blue < 90 for red,green,blue in zip(raw[0::3],raw[1::3],raw[2::3]))
        w.ok('emoji in the message box has colour',yellow > 15,(crop,yellow))
        screen.click(640,350,button=4)
        snap('wheel')
        screen.key('ctrl+comma')
        p.see('=General',s=6)
        snap('settings')
        screen.key('Escape')
        time.sleep(.4)
        inbox.inbox(p)
        snap('inbox')
        files.files(p,'wheels')
        snap('files')
        terminal.open_it(p)
        terminal.says(p,'echo $((6*7))','42')
        snap('terminal')
    finally:
        p.quit()

def geometry(screen,rig):
    def begin():
        p=w.Windowed(screen,rig,name='geometry')
        win=w.entry(p,'baude-blood')[0]
        p.see('Water the seedlings',s=20)
        time.sleep(1)
        screen.focus(win)
        return p,win
    p,win=begin()
    try:
        subprocess.run(['icesh','-w',str(win),'setGeometry','965x695+220+161'],env={**screen.env(),'HOME':str(screen.tmp),'PATH':'/usr/bin:/bin'},check=True)
        time.sleep(1)
        screen.focus(win)
        before=screen.offset,p.now.size
        print('before',before,flush=True)
        assert before[0][0]>100
    finally:
        p.quit()
    p,win=begin()
    try:
        after=screen.offset,p.now.size
        print('after',after,flush=True)
        assert before==after
    finally:
        p.quit()

if __name__ == '__main__':
    (w.TOP/'.tmp/shots').mkdir(exist_ok=True,parents=True)
    screen = Ice()
    try:
        for name in sys.argv[1:]:
            if name in ('light','dark'): tour(screen,w.rigs.running(),name)
            elif name=="geometry": geometry(screen,w.rigs.running())
            else: w.CHECKS[name](screen,w.rigs.running())
    finally: screen.end()
