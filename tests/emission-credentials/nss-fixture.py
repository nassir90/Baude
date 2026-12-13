import ctypes as c, pathlib, json, base64, sys
# Usage on macOS with Firefox installed: python3 nss-fixture.py OUTPUT_DIRECTORY
p=pathlib.Path(sys.argv[1]);p.mkdir(parents=True,exist_ok=False)
glue=c.CDLL('/Applications/Firefox.app/Contents/MacOS/libmozglue.dylib',mode=c.RTLD_GLOBAL)
n=c.CDLL('/Applications/Firefox.app/Contents/MacOS/libnss3.dylib')
class Item(c.Structure): _fields_=[('type',c.c_int),('data',c.c_void_p),('len',c.c_uint)]
n.NSS_InitReadWrite.argtypes=[c.c_char_p];n.NSS_InitReadWrite.restype=c.c_int
n.PK11_GetInternalKeySlot.restype=c.c_void_p
n.PK11_InitPin.argtypes=[c.c_void_p,c.c_char_p,c.c_char_p];n.PK11_InitPin.restype=c.c_int
n.PK11_FreeSlot.argtypes=[c.c_void_p]
n.PK11SDR_EncryptWithMechanism.argtypes=[c.c_void_p,c.POINTER(Item),c.c_ulong,c.POINTER(Item),c.POINTER(Item),c.c_void_p];n.PK11SDR_EncryptWithMechanism.restype=c.c_int
n.SECITEM_ZfreeItem.argtypes=[c.POINTER(Item),c.c_int]
assert n.NSS_InitReadWrite(('sql:'+str(p)).encode())==0
slot=n.PK11_GetInternalKeySlot();assert slot
assert n.PK11_InitPin(slot,None,b'')==0
n.PK11_FreeSlot(slot)
def encrypted(value):
 b=c.create_string_buffer(value);data=Item(0,c.cast(b,c.c_void_p),len(value));key=Item(0,None,0);out=Item(0,None,0)
 assert n.PK11SDR_EncryptWithMechanism(None,c.byref(key),0x1082,c.byref(data),c.byref(out),None)==0
 result=base64.b64encode(c.string_at(out.data,out.len)).decode();n.SECITEM_ZfreeItem(c.byref(out),0);return result
(p/'logins.json').write_text(json.dumps({'logins':[{'hostname':'https://example.test','encryptedUsername':encrypted(b'demo'),'encryptedPassword':encrypted(b'synthetic-password')}]}))
assert n.NSS_Shutdown()==0
print('Generated synthetic NSS password fixture')
