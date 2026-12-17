"""Build both offline viewers and stage the full 22-model import in a new directory."""
import argparse
import gzip
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SOUNDS = REPO / 'client/src/main/resources/assets/sector0/sounds/weapon'
BELTS = {'s0_pkm', 's0_m249', 's0_m240b'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', required=True, type=Path, help='New directory outside the checkout')
    parser.add_argument('--check', action='store_true', help='Fail if staged assets differ from the checkout')
    parser.add_argument('--moves', type=Path, default=HERE / 'data/moves.json.gz',
                        help='Preview an alternate pack-moves.cjs output without replacing the snapshot')
    args = parser.parse_args()
    root = args.out.resolve()
    if root.is_relative_to(REPO) or root.exists():
        parser.error('Choose a new --out directory outside the checkout')
    if not __debug__:
        parser.error('The importers depend on Python assertions. Disable -O and PYTHONOPTIMIZE.')
    modules = Path(os.environ.get('SECTOR0_MODULES', HERE / 'node_modules')).resolve()
    if not shutil.which('node') or not all((modules / m).is_dir() for m in ['three', 'esbuild']):
        parser.error('Need Node.js and SECTOR0_MODULES pointing to node_modules with three and esbuild')
    env = dict(os.environ, SECTOR0_MODULES=str(modules), SECTOR0_SOUNDS=str(SOUNDS), FPS='60')

    def run(folder, *cmd):
        subprocess.run(cmd, cwd=folder, env=env, check=True)

    models = {}
    for path in sorted((HERE / 'models').glob('*.json')):
        model = json.loads(path.read_bytes())
        key = path.stem
        if key != model['id'] or not (REPO / 'assets/weapons' / key / 'arsenal20').is_dir():
            raise ValueError(f'Unexpected weapon id in {path.name}')
        models[key] = model
    if len(models) != 22 or not BELTS <= models.keys():
        raise ValueError('This snapshot expects the 22 Arsenal models')
    root.mkdir(parents=True)
    (root / 'outputs').mkdir()
    (root / 'tools').mkdir()
    importer = root / 'tools/import_arsenal20.py'
    # The importer uses its own file path to determine its destination.
    shutil.copyfile(REPO / 'tools' / importer.name, importer)
    base = root / 'work/arms20'
    lab = root / 'work/arms24'
    moves = gzip.decompress(args.moves.read_bytes())
    for folder in (base, lab):
        folder.mkdir(parents=True)
        for f in (HERE / folder.name).iterdir():
            if f.suffix in {'.cjs', '.js', '.html', '.py'}:
                shutil.copyfile(f, folder / f.name)
        (folder / 'moves.json').write_bytes(moves)
        shutil.copyfile(HERE / 'data/avatar.json', folder / 'avatar.json')
    for shared in ('scene.js', 'bipod.js'):
        shutil.copyfile(base / shared, lab / shared)
    shutil.copyfile(HERE / 'data/bones.json', base / 'bones.json')
    (base / 'allitems.json').write_text(json.dumps(models, ensure_ascii=False), 'utf8')
    run(base, 'node', 'build.cjs')
    shutil.copyfile(base / 'allitems.json', lab / 'allitems.json')
    run(lab, 'node', 'make24.cjs')
    run(base, 'node', 'pack.cjs')
    py = (sys.executable, '-B', '-X', 'utf8')
    run(root, *py, importer, base / 'export20')
    run(lab, *py, 'import-belts.py', root, '--write')
    run(lab, *py, 'check-belts.py', root)

    changed = []
    total = 0
    for key in models:
        rel = Path('assets/weapons') / key / 'arsenal20'
        expected = {'manifest.json', 'mesh.bin', 'motion.bin', 'atlas.png'}
        if key in BELTS:
            expected.add('belt.bin')
        if {p.name for p in (root / rel).iterdir()} != expected:
            raise ValueError(f'Incomplete or unexpected export for {key}')
        for name in sorted(expected | {p.name for p in (REPO / rel).glob('*') if p.is_file()}):
            staged, current = root / rel / name, REPO / rel / name
            if not staged.exists() or not current.exists() or staged.read_bytes() != current.read_bytes():
                changed.append((rel / name).as_posix())
            total += 1
    (root / 'changed.txt').write_text(''.join(f'{p}\n' for p in changed), 'utf8')
    print(f'{len(models)} models, {total} files, {len(changed)} differences. Output: {root}')
    if args.check and changed:
        raise SystemExit('Asset mismatch. See changed.txt in the output directory.')


if __name__ == '__main__':
    main()
