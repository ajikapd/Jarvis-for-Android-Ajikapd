#!/usr/bin/env python3
"""Prepare immutable APK metadata; verify anonymous HTTPS delivery before manifest activation.
This tool never uploads, signs, or modifies a live manifest.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

PACKAGES = {'free': 'com.jarvis.assistant'}
CERTIFICATES = {'free': '27eaf9025d9d2cf9582f08430d0a90587975b341fc184218fe727ae5e70001c9'}

def sha256(path):
    h=hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda:f.read(1024*1024),b''): h.update(chunk)
    return h.hexdigest()

def validate_url(value, host=None):
    u=urllib.parse.urlsplit(value)
    if u.scheme!='https' or not u.hostname or u.username or u.password or u.fragment or u.port not in (None,443):
        raise ValueError('Only plain HTTPS URLs on port 443 are allowed')
    if host and u.hostname!=host: raise ValueError('Redirect or APK escaped allowed host')
    return u.hostname

class Redirects(urllib.request.HTTPRedirectHandler):
    def __init__(self,host): self.host=host
    def redirect_request(self,req,fp,code,msg,headers,newurl):
        validate_url(newurl,self.host)
        return super().redirect_request(req,fp,code,msg,headers,newurl)

def verify_public(m):
    host=validate_url(m['apk_url'])
    opener=urllib.request.build_opener(Redirects(host))
    req=urllib.request.Request(m['apk_url'],headers={'Cache-Control':'no-cache','Accept-Encoding':'identity'})
    digest=hashlib.sha256();size=0
    with opener.open(req,timeout=30) as r:
        if r.status!=200:raise ValueError('Public APK did not return HTTP 200')
        validate_url(r.url,host)
        while True:
            data=r.read(1024*1024)
            if not data:break
            size+=len(data)
            if size>m['size_bytes']:raise ValueError('Public file too large')
            digest.update(data)
    if size!=m['size_bytes'] or digest.hexdigest()!=m['sha256']:
        raise ValueError('Public APK size or SHA-256 mismatch')

def tool_output(tool,*args):
    result=subprocess.run([str(tool),*map(str,args)],capture_output=True,text=True)
    if result.returncode:raise ValueError(f'{Path(tool).name} verification failed')
    return result.stdout

def prepare(a):
    apk=a.apk.resolve()
    validate_url(a.base_url)
    sdk=Path(a.build_tools)
    certs=tool_output(sdk/'apksigner','verify','--print-certs',apk)
    hashes=re.findall(r'certificate SHA-256 digest: ([0-9a-fA-F]+)',certs)
    if len(hashes)!=1 or hashes[0].lower()!=CERTIFICATES[a.edition]:
        raise ValueError('APK signer does not match the device baseline for this edition')
    badging=tool_output(sdk/'aapt','dump','badging',apk)
    package=re.search(r"package: name='([^']+)' versionCode='(\d+)' versionName='([^']*)'",badging)
    min_sdk=re.search(r"sdkVersion:'(\d+)'",badging)
    if not package or package[1]!=PACKAGES[a.edition] or not min_sdk:
        raise ValueError('Wrong package or APK metadata missing')
    build=int(package[2]);installed=14 if a.edition=='free' else 57
    if build<=installed:raise ValueError('Build must exceed the installed device baseline')
    if "application-debuggable" in badging:raise ValueError('Production APK must not be debuggable')
    with zipfile.ZipFile(apk) as z:
        abis=sorted({n.split('/')[1] for n in z.namelist() if n.startswith('lib/') and n.endswith('.so')})
    if not abis:raise ValueError('Expected standalone APK with native libraries')
    minimum=1
    if a.previous:
        prev=json.loads(a.previous.read_text())
        if prev['edition']!=a.edition or prev['channel']!=a.channel or prev['application_id']!=package[1]:
            raise ValueError('Previous manifest belongs to a different edition/channel')
        if build<=prev['latest_build']:raise ValueError('New build must be greater than previous latest_build')
        minimum=prev['min_supported_build']
    manifest={'schema_version':1,'edition':a.edition,'application_id':package[1],'channel':a.channel,
        'updates_enabled':True,'latest_build':build,'min_supported_build':minimum,'version_name':package[3],
        'min_sdk':int(min_sdk[1]),'supported_abis':abis,
        'apk_url':f'{a.base_url.rstrip("/")}/android/{a.edition}/releases/{build}/app.apk',
        'sha256':sha256(apk),'size_bytes':apk.stat().st_size,
        'release_notes':a.notes.read_text().strip() if a.notes else ''}
    if len(manifest['release_notes'])>8192:raise ValueError('Release notes too long')
    a.output.parent.mkdir(parents=True,exist_ok=True)
    with a.output.open('x') as out:json.dump(manifest,out,ensure_ascii=False,indent=2);out.write('\n')
    print(f'Prepared {a.edition} build {build}. Minimum remains {minimum}. No upload or activation performed.')

def main():
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest='command',required=True)
    prep=sub.add_parser('prepare')
    prep.add_argument('--edition',choices=PACKAGES,required=True);prep.add_argument('--channel',choices=['test','stable'],required=True)
    prep.add_argument('--apk',type=Path,required=True);prep.add_argument('--base-url',required=True)
    prep.add_argument('--build-tools',required=True);prep.add_argument('--previous',type=Path)
    prep.add_argument('--notes',type=Path);prep.add_argument('--output',type=Path,required=True)
    verify=sub.add_parser('verify-public');verify.add_argument('manifest',type=Path)
    config=sub.add_parser('configure');config.add_argument('manifest',type=Path)
    config.add_argument('--minimum',type=int);config.add_argument('--enabled',choices=['true','false'])
    config.add_argument('--confirm-config-change',action='store_true');config.add_argument('--output',type=Path,required=True)
    a=p.parse_args()
    if a.command=='prepare':prepare(a);return
    m=json.loads(a.manifest.read_text())
    if a.command=='verify-public':verify_public(m);print('Anonymous public download verified: size and SHA-256 match.');return
    if not a.confirm_config_change:raise ValueError('Explicit --confirm-config-change required for policy changes')
    if a.minimum is not None:
        if not 0<a.minimum<=m['latest_build']:raise ValueError('Invalid minimum')
        if a.minimum>m['min_supported_build']:verify_public(m)
        m['min_supported_build']=a.minimum
    if a.enabled is not None:
        m['updates_enabled']=a.enabled=='true'
        if m['updates_enabled']:verify_public(m)
    with a.output.open('x') as out:json.dump(m,out,ensure_ascii=False,indent=2);out.write('\n')
    print('Local policy candidate prepared. Live manifest unchanged; activate only after owner approval.')

if __name__=='__main__':
    try:main()
    except (ValueError,OSError,KeyError) as e:
        print(f'Release operation failed: {e}',file=sys.stderr);sys.exit(1)
