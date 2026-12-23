"""Offline checks of the exact release assets. Run on the Mac build host."""
import hashlib, os, plistlib, struct, subprocess, sys, tempfile, zipfile
from pathlib import Path

dist=Path(sys.argv[1]).resolve()
target=Path(os.environ.get('CARGO_TARGET_DIR','target'))
prefix='Wenjian-Rust-0.2-'
files=[]
def check(*args):
    return subprocess.check_output(args,text=True,stderr=subprocess.STDOUT)
def guard(test,msg):
    if not test:
        raise SystemExit(msg)
def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

for suffix in ('macOS-arm64.zip','iOS-Simulator-arm64.zip','iOS-Unsigned.ipa','Windows-x64-Setup.exe','Android-arm64.apk'):
    p=dist/(prefix+suffix)
    files.append(digest(p)+'  '+p.name)
    guard(p.stat().st_size>1024*1024,"Incomplete installer")
    if suffix.startswith('Windows'):
        content=p.read_bytes()
        guard(content.startswith(b'MZ') and b'NullsoftInst' in content,'Not NSIS')
        guard(Path(str(p)+'.sha256').read_text().split()[0]==digest(p),'Windows checksum mismatch')
        app=(target/'x86_64-pc-windows-gnu/release/wenjian-windows.exe').read_bytes()
        pe=struct.unpack_from('<I',app,60)[0]
        guard(app[pe:pe+6]==b'PE\0\0\x64\x86','Expected x86_64')
        continue
    with zipfile.ZipFile(p) as z:
        names=z.namelist()
        guard(z.testzip() is None and len(set(names))==len(names),"Corrupt or duplicate archive members")
        for n in names:
            guard(not n.startswith(('/','__MACOSX')) and '..' not in n.split('/') and not Path(n).name.startswith('._'),n)
            guard(not n.lower().endswith(('.sqlite','.sqlite3','.db','.jks','.p12','.keystore','.pem','.env','.epub','.pdf','.mobileprovision','.ds_store')),n)
        if not suffix.startswith('mac'):
            for asset in ('pdf.mjs','pdf.worker.mjs'):
                guard(any(n.endswith('/pdf/build/'+asset) for n in names),asset)
        if suffix.endswith('apk'):
            guard('lib/arm64-v8a/libwenjian_mobile.so' in names,'Android ABI')
            lib=z.read('lib/arm64-v8a/libwenjian_mobile.so')
            guard(lib[:4]==b'\x7fELF' and lib[18:20]==b'\xb7\x00' and b'Java_com_wenjian_rust_mobile' in lib,'JNI or ABI')
            tools=Path(os.environ.get('WENJIAN_ANDROID_BUILD_TOOLS','target/mobile-tools/tool-build/android-15'))
            check(tools/'zipalign','-c','-P','16','4',p)
            cert=check(tools/'apksigner','verify','--print-certs',p)
            guard('certificate SHA-256 digest: 7217ebc02434bfbe80500e1ee93fe38228b77d7e772164af92edd34e3f6d3333' in cert,'Signing identity changed since v0.1')
            guard("name='com.wenjian.rust.mobile' versionCode='57' versionName='0.2'" in check(tools/'aapt2','dump','badging',p),'Android version')
            continue
        mac=suffix.startswith('mac')
        app=('Payload/' if suffix.endswith('ipa') else '')+'Wenjian.app'
        root=app+('/Contents/' if mac else '/')
        data=plistlib.loads(z.read(root+'Info.plist'))
        guard(data['CFBundleShortVersionString']=='0.2.0' and data['CFBundleVersion']=='57',suffix)
        guard(data['CFBundleIdentifier']==('com.wenjian.local-rust.native-preview' if mac else 'com.wenjian.rust.mobile'),suffix)
        with tempfile.TemporaryDirectory() as tmp:
            check('ditto','-x','-k',p,tmp)
            exe=Path(tmp)/root/('MacOS' if mac else '')/data['CFBundleExecutable']
            guard(check('lipo','-archs',exe).strip()=='arm64','Architecture')
            platform='MACOS' if mac else ('IOSSIMULATOR' if 'Simulator' in suffix else 'IOS')
            guard(('platform '+platform+'\n') in check('xcrun','vtool','-show-build',exe),suffix)
            if not suffix.endswith('ipa'):
                check('codesign','--verify','--strict','--deep',Path(tmp)/app)
            else:
                guard(not any('_CodeSignature' in n for n in names),'Unexpected signed IPA')
out=dist/(prefix+'SHA256SUMS.txt')
out.write_text('\n'.join(files)+'\n',encoding='ascii')
print('PASS',len(files),'packages')
print(check('shasum','-a','256',out))
