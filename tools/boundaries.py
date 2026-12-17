"""Deny unreviewed Cargo edges including renamed, optional, dev and build dependencies."""
from pathlib import Path
import json,subprocess,re,sys,shutil,tempfile
ROOT=Path(__file__).resolve().parents[1]
class Violation(Exception):pass
def check(root):
    allowed=json.loads((root/'tools/arc/policy.json').read_text())
    data=json.loads(subprocess.check_output(['cargo','metadata','--format-version','1','--locked','--offline','--no-deps'],cwd=root))
    expected={'rr-'+name for name in allowed}
    packages={p['name']:p for p in data['packages']}
    if set(packages)!=expected or len(data['workspace_members'])!=len(expected):raise Violation('unreviewed workspace membership')
    def visit(name,path):
        if name in path or name not in allowed:raise Violation('cycle or unknown module '+name)
        for target in allowed[name]:visit(target,path+[name])
    for name in allowed:visit(name,[])
    edges=0
    for name,deps in allowed.items():
        folder=root/'crates'/name
        package=packages['rr-'+name]
        if Path(package['manifest_path']).resolve()!=folder/'Cargo.toml':raise Violation('misplaced '+name)
        for target in package['targets']:
            if name=='node' and target['kind']==['bin'] and target['name']=='rr-node' and Path(target['src_path']).resolve()==folder/'src/main.rs':continue
            if name=='modules' and target['kind']==['custom-build'] and Path(target['src_path']).resolve()==folder/'build.rs':continue
            if target['kind']==['test'] and Path(target['src_path']).resolve().is_relative_to(folder/'tests') and target['src_path'].endswith('.rs'):continue
            if target['kind']!=['lib'] or Path(target['src_path']).resolve()!=folder/'src/lib.rs':raise Violation('unexpected target '+name)
        for source in folder.rglob('*.rs'):
            if source.is_symlink() or re.search(r'#\s*\[\s*path\s*=|\binclude(?:_str|_bytes)?\s*!',source.read_text()):
                raise Violation('source bypass '+str(source))
        for dep in package['dependencies']:
            approved={'sharding':{'core_affinity'},'scripting':{'mlua'},'persistence':{'crc32fast','bincode','serde'},'keyspace':{'serde'},'transport':{'rustls'}}
            if dep['name'] in approved.get(name,set()) and dep.get('source')=='registry+https://github.com/rust-lang/crates.io-index' and not dep['rename'] and dep['kind'] is None:continue
            target=dep['name'].removeprefix('rr-')
            if dep['name'] not in expected or target not in deps:
                raise Violation(f'forbidden {name} -> {target}')
            if not dep.get('path') or Path(dep['path']).resolve()!=root/'crates'/target:
                raise Violation('non-workspace dependency '+target)
            edges+=1
    return len(packages),edges

def negative():
    with tempfile.TemporaryDirectory() as d:
        p=Path(d).resolve()
        shutil.copytree(ROOT/'crates',p/'crates')
        (p/'tools/arc').mkdir(parents=True)
        for f in ['Cargo.toml','Cargo.lock','tools/arc/policy.json']:shutil.copy(ROOT/f,p/f)
        with (p/'crates/resp/Cargo.toml').open('a') as f:
            f.write('\n[dev-dependencies]\nhidden = {package="rr-persistence", path="../persistence"}\n')
        subprocess.run(['cargo','generate-lockfile','--offline'],cwd=p,check=True)
        try:check(p)
        except Violation as e:
            if str(e)!='forbidden resp -> persistence':raise
            print('PASS: rejected renamed resp -> persistence dev dependency')
        else:raise AssertionError('illegal edge accepted')
if __name__=='__main__':
    print('PASS: %d members and %d direct edges'%check(ROOT))
    if '--self-test' in sys.argv:negative()
