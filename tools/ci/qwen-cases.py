"""Run one supervised batch of local-model shell tests. The model supplies action names only."""
import argparse
import collections
import contextlib
import errno
import fcntl
import hashlib
import json
import platform
from pathlib import Path
import random
import re
import runpy
import sqlite3
import struct
import subprocess
import tempfile
import termios
import time
from importlib.metadata import version

ACTIONS = {
    'CACHE': 'hash q', 'LOOK': 'command -v q; echo looked:$?', 'RUN': 'q; echo ran:$?',
    'REMOVE': 'if [ -f ./q ]; then /bin/mv ./q saved; fi',
    'RESTORE': 'if [ -f ./saved ]; then /bin/mv saved ./q; fi',
    'CLEAR': 'hash -r', 'REL': 'PATH=.:bin', 'ABS': 'PATH=./here:$HOME/bin',
    'SWAP': 'PATH=bin:.', 'EXPLICIT': 'hash -p bin/q q',
}
PICK = {'APPLE': 'apple', 'SNOW': '雪', 'MISS': 'zzz'}
END = {'ENTER': b'\r', 'ESC': b'\x1b', 'CANCEL': b'\x07'}
WORDS = ['apple', 'berry', '雪 山']
PICKER_ACTIONS = [*PICK, 'BS', 'DOWN', 'UP', 'NARROW', 'WIDE']
FOCUS = {
    'lookup': {
        'REMOVE RUN RESTORE': 'restore the local file after running the fallback',
        'EXPLICIT REMOVE RESTORE': 'remove and restore the local file after an explicit binding',
        'SWAP CLEAR': 'change search order and then clear the command cache',
        'ABS REMOVE': 'remove the local file after choosing the directory alias',
    },
    'picker': {
        'DOWN UP': 'return to an earlier selection using an arrow',
        'DOWN DOWN DOWN': 'try to move past the last item',
        'MISS DOWN': 'try navigating with an empty result list',
        'NARROW DOWN WIDE': 'change the selection while narrow, then expand the display',
        'SNOW BS': 'erase a Japanese filter character',
    },
}
MODEL_ID = 'qwen4-35b-a3b-openuncensored'
MODEL = f'alignllm/{MODEL_ID}'
GATEWAY = 'http://llm-gateway.local/v1'
# Request alternatives for each batch even when the user's default model is greedy.
PROPOSAL_BODY = {
    'enable_thinking': False, 'preserve_thinking': False,
    'temperature': 0.7, 'top_p': 0.8, 'top_k': 20, 'presence_penalty': 1.5,
}


def verify_gateway(binary, directory, *mode):
    # OpenCode applies inline environment settings after the project configuration.
    config = subprocess.run([binary, 'debug', 'config', *mode], cwd=directory,
                            capture_output=True, check=True, timeout=15)
    provider_url = model_url = None
    model_id = MODEL_ID
    model_body = {}
    for source in json.loads(config.stdout):
        provider = source.get('info', {}).get('providers', {}).get('alignllm', {})
        provider_url = provider.get('settings', {}).get('baseURL', provider_url)
        model = provider.get('models', {}).get(MODEL_ID, {})
        model_url = model.get('settings', {}).get('baseURL', model_url)
        model_id = model.get('modelID', model_id)
        model_body.update(model.get('body', {}))
    if provider_url != GATEWAY or model_url not in (None, GATEWAY) or model_id != MODEL_ID:
        raise RuntimeError('Configure the OpenCode alignllm provider to use Qwen 4 through the LLM gateway')
    if any(type(model_body.get(key)) is not type(value) or model_body[key] != value
           for key, value in PROPOSAL_BODY.items()):
        raise RuntimeError('OpenCode overrides the Qwen 4 proposal settings')


def query(binary, topic, recent, seed):
    rng = random.Random(seed)
    choices = list(FOCUS[topic])
    rng.shuffle(choices)
    focus = min(choices, key=lambda route: sum(' ' + route + ' ' in ' ' + ops + ' ' for ops in recent))
    description = (
        'Fresh cwd initially has ./q (LOCAL) and bin/q (BIN), PATH=.:bin. '
        'here links to cwd. CACHE hashes q, LOOK reports q, RUN invokes q, REMOVE moves ./q aside, '
        'RESTORE returns it, CLEAR clears hashes, REL sets PATH=.:bin, ABS sets ./here:$HOME/bin, '
        'SWAP sets bin:., EXPLICIT binds q to bin/q.'
        if topic == 'lookup' else
        'A fresh filtered picker on apple, berry, 雪 山. DOWN selects next, UP selects previous. At either end the selection wraps. '
        'APPLE, SNOW, MISS append apple, 雪, zzz to the filter. BS deletes one query character. '
        'NARROW and WIDE each take no arguments. There are initially three choices. '
        'After APPLE or SNOW there is one choice, after MISS there are none. '
        'An initial MISS followed by three BS actions restores the full list. No accepting zero matches.'
    )
    vocabulary = list(ACTIONS) if topic == 'lookup' else PICKER_ACTIONS
    task = ('The runner observes the lookup or executes the command after your actions.' if topic == 'lookup'
            else 'Rows 1-3 must leave a selectable candidate. Rows 4-6 will be cancelled by the runner.')
    prompt = (description + '\n' + task + '\nAllowed words only: ' + ' '.join(vocabulary) +
              '. Each word is a complete action, with no arguments. Return six lines of 1 to 6 words. '
              'Number the lines 1. through 6. Write a different sequence on each line. '
              'Output only the six numbered sequences. End immediately after sequence 6. '
              'In one line try to ' + FOCUS[topic][focus] + '. In the other five, try other states.')
    deny = [{'action': '*', 'resource': '*', 'effect': 'deny'}]
    with tempfile.TemporaryDirectory() as wd:
        Path(wd, 'opencode.json').write_text(json.dumps({
            'providers': {'alignllm': {
                'package': '@opencode/ai/providers/openai-compatible/responses',
                'settings': {'baseURL': GATEWAY},
                'models': {MODEL_ID: {
                    'name': 'Qwen4 35B A3B OpenUncensored',
                    'capabilities': {'temperature': False, 'reasoning': {'supported': False}},
                    'body': PROPOSAL_BODY,
                }},
            }},
            'agents': {'qa-proposer': {'mode': 'primary', 'description': 'Propose action sequences only',
                                      'permissions': deny}}, 'policies': [{'permissions': deny}]}))
        # Stock OpenCode uses its service. Local wrappers can select standalone for run.
        verify_gateway(binary, wd)
        verify_gateway(binary, wd, '--standalone')
        result = subprocess.run([binary, 'run', '--archived', '--model', MODEL, '--agent', 'qa-proposer',
                                 '--format', 'json', prompt], cwd=wd, capture_output=True, timeout=105)
        if result.returncode:
            raise RuntimeError(f'OpenCode exited {result.returncode}')
        events = [json.loads(line) for line in result.stdout.splitlines() if line.strip()]
        if any(e['type'] in ('error', 'tool_use') for e in events):
            raise RuntimeError('OpenCode reported a tool action or error')
        reply = '\n'.join(e['part']['text'] for e in events if e['type'] == 'text').strip()
        if not reply:
            raise RuntimeError('empty OpenCode reply')
        return [line.strip() for line in reply.splitlines()
                if line.strip() and not line.strip().startswith('```')][:24]


def proposal_slots(lines, stats):
    clean = [re.sub(r'^[-*]\s+', '', line).strip('` ') for line in lines]
    labels = [re.fullmatch(r'([0-9]+)[.)]\s*(.*)', line) for line in clean]
    if any(labels):
        slots = {}
        for label in labels:
            if not label or label[1] not in ('1', '2', '3', '4', '5', '6'):
                stats['qwen malformed label'] += 1
                continue
            slot = int(label[1]) - 1
            if slot in slots:
                stats['qwen repeated label'] += 1
                slots[slot] = ''  # An ambiguous slot fails grammar validation.
            else:
                slots[slot] = label[2].strip('` ')
    else:
        slots = dict(enumerate(clean[:6]))
    if len(slots) < 6:
        stats['qwen missing'] = 6 - len(slots)
    return slots


def lookup(binary, ops):
    with tempfile.TemporaryDirectory() as wd:
        home = Path(wd)
        (home / 'here').symlink_to('.', target_is_directory=True)
        (home / 'bin').mkdir()
        for name, marker in [('q', 'LOCAL'), ('bin/q', 'BIN')]:
            file = home / name
            file.write_text('#!/bin/sh\necho ' + marker + '\n')
            file.chmod(0o700)
        # Logging each action status also detects failures hidden by a later successful operation.
        script = 'PATH=.:bin\n' + '\n'.join(ACTIONS[op] + '\nprintf "step=%s\\n" "$?"' for op in ops)
        run = subprocess.run([binary, '--noprofile', '--norc', '-c', script, 'qa'], cwd=wd,
                             env={'HOME': wd, 'LC_ALL': 'C', 'PATH': '/bin:/usr/bin'},
                             capture_output=True, timeout=5)
        return [run.returncode, run.stdout.decode().replace(wd, '<cwd>'), bool(run.stderr)]


def lookup_expected(ops, bash_result):
    # Bash retains the relative winner on restoration. Tonari promises to
    # check the earlier cwd first. Adapt only that step of the reference trace.
    status, output, diagnostic = bash_result
    steps = output.split('step=0\n')
    if len(steps) != len(ops) + 1 or steps[-1] or diagnostic or status:
        raise RuntimeError('lookup fixture failed in reference shell')
    local = True
    path = 'REL'
    cache = None
    for index, op in enumerate(ops):
        if op == 'REMOVE':
            local = False
        elif op == 'RESTORE':
            local = True
        elif op in ('REL', 'ABS', 'SWAP', 'CLEAR'):
            if op != 'CLEAR':
                path = op
            cache = None
        elif op == 'EXPLICIT':
            cache = 'explicit'
        elif op in ('CACHE', 'LOOK', 'RUN'):
            if path == 'REL' and local and cache == 'bin':
                if op == 'LOOK':
                    steps[index] = './q\nlooked:0\n'
                elif op == 'RUN':
                    steps[index] = 'LOCAL\nran:0\n'
            if op == 'CACHE' or (op == 'RUN' and (cache is None or (cache == 'local' and not local))):
                cache = 'local' if local and path != 'SWAP' else 'bin'
    return [status, 'step=0\n'.join(steps), diagnostic]


def picker_frame(screen, query, matches, index):
    compact = screen.screen.lines == 2
    lines = [line.rstrip() for line in screen.lines]
    position = index + 1 if matches else 0
    preview = 'ED> pick ' + (matches[index].replace(' ', r'\ ') if matches else '')
    choices = [('»' if i == index else ' ') + word for i, word in enumerate(matches)] or ['(no matches)']
    # At 80 columns these three fixed choices occupy one row with
    # ten-cell columns. The only wide label is always last.
    frame = [preview.rstrip()]
    if not compact:
        frame.append(''.join(choice.ljust(10) for choice in choices).rstrip())
    label = f'[{position}/{len(matches)}] filter> ' + query
    row = len(frame)
    frame.append(label.rstrip())
    return (lines[:len(frame)] == frame and not any(lines[len(frame):])
            and screen.screen.cursor.y == row and screen.adjacent(label))


def picker(binary, ops, observer):
    query_text, index, matches = '', 0, WORDS
    frames = []
    pinned = False
    for op in ops[:-1]:
        if op in ('NARROW', 'WIDE'):
            key = op
        elif op == 'DOWN':
            pinned = True
            index = (index + 1) % max(1, len(matches))
            key = b'\x1b[B'
        elif op == 'UP':
            pinned = True
            index = (index - 1) % max(1, len(matches))
            key = b'\x1b[A'
        else:
            query_text = query_text[:-1] if op == 'BS' else query_text + PICK[op]
            key = b'\x7f' if op == 'BS' else PICK[op].encode()
            old = matches[index] if matches and pinned else None
            matches = [word for word in WORDS if query_text in word]
            index = matches.index(old) if old in matches else 0
        frames.append((key, query_text, matches, index))
    accept = ops[-1] == 'ENTER'
    if accept and not matches:
        raise ValueError('no candidate to accept')
    expected = ([matches[index]] if accept else []) + ['MARK']
    with tempfile.TemporaryDirectory() as wd:
        home = Path(wd)
        for word in WORDS:
            (home / word).touch()
        observer['rc_file'](home, """pick() { printf '%s\\0' "$#" "$@" >result; }
items() { COMPREPLY=(apple berry '雪 山'); }
complete -o filenames -o nosort -F items pick
""")
        with observer['terminal'](binary, home) as screen:
            screen.observe(b'', lambda: screen.adjacent('ED> '))
            screen.observe(b'pick \t\x13', lambda: picker_frame(screen, '', WORDS, 0))
            for key, query_text, matches, index in frames:
                def frame():
                    return picker_frame(screen, query_text, matches, index)

                if isinstance(key, str):
                    narrow = key == 'NARROW'
                    rows, cols = (2, 48) if narrow else (24, 80)
                    if (screen.screen.lines, screen.screen.columns) == (rows, cols):
                        if not frame():
                            return ['incorrect frame at unchanged size', rows, cols, screen.lines]
                        continue
                    fcntl.ioctl(screen.fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
                    screen.screen.resize(lines=rows, columns=cols)
                    screen.observe(b'', frame)
                else:
                    screen.observe(key, frame)
            draft = 'ED> pick '
            if accept:
                draft += expected[0].replace(' ', r'\ ') + ' '
            screen.observe(END[ops[-1]], lambda: screen.caret_text() == (draft, ''))
            result = home / 'result'
            screen.observe(b' MARK\r', lambda: result.exists() and screen.adjacent('ED> '))
            actual = result.read_bytes().split(b'\0')
            if actual != [str(len(expected)).encode(), *(w.encode() for w in expected), b'']:
                return ['argv', repr(actual), expected]
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('candidate', 'bash', 'opencode', 'state'):
        parser.add_argument('--' + name, type=Path, required=True)
    args = parser.parse_args()
    args.state.mkdir(parents=True, exist_ok=True)
    with (args.state / 'lock').open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        # Resolve a published symlink once so replays all use the identical immutable binary.
        candidate, bash = args.candidate.resolve(strict=True), args.bash.resolve(strict=True)
        build = hashlib.sha256(candidate.read_bytes()).hexdigest()
        observer_path = Path(__file__).with_name('whole-editor.py')
        environment = (platform.system(), platform.release(), platform.machine(), version('pyte'), version('wcwidth'))
        inputs = [build, hashlib.sha256(bash.read_bytes()).hexdigest(),
                  hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                  hashlib.sha256(observer_path.read_bytes()).hexdigest(), *environment]
        identity_hash = hashlib.sha256(json.dumps(inputs).encode()).hexdigest()
        with contextlib.closing(sqlite3.connect(args.state / 'qa.sqlite3')) as db:
            db.execute('CREATE TABLE IF NOT EXISTS contexts (id TEXT PRIMARY KEY, inputs TEXT)')
            db.execute('INSERT OR IGNORE INTO contexts VALUES (?,?)', (identity_hash, json.dumps(inputs)))
            db.execute('CREATE TABLE IF NOT EXISTS batches (id INTEGER PRIMARY KEY, time INTEGER, context TEXT, topic TEXT, stats TEXT)')
            db.execute('CREATE TABLE IF NOT EXISTS cases (context TEXT, topic TEXT, ops TEXT, source TEXT, verdict TEXT, evidence TEXT, PRIMARY KEY(context, topic, ops))')
            db.execute('CREATE TABLE IF NOT EXISTS proposals (batch INTEGER PRIMARY KEY, lines TEXT)')
            db.execute('CREATE TABLE IF NOT EXISTS batch_models (batch INTEGER PRIMARY KEY, model TEXT NOT NULL)')
            last = db.execute('SELECT COALESCE(MAX(id),0) FROM batches').fetchone()[0]
            db.execute("UPDATE batches SET stats=json_remove(json_set(stats, '$.interrupted', 1), '$.running') WHERE json_extract(stats, '$.running')=1")
            topic = 'picker' if last % 2 else 'lookup'
            observer = runpy.run_path(str(Path(__file__).with_name('whole-editor.py'))) if topic == 'picker' else None
            endings = ['ENTER'] * 3 + ['ESC', 'CANCEL', 'ESC'] if observer else ['LOOK', 'RUN'] * 3
            allowed = PICKER_ACTIONS if observer else list(ACTIONS)
            recent = [r[0] for r in db.execute('SELECT ops FROM cases WHERE topic=? ORDER BY rowid DESC LIMIT 72', (topic,))]
            stats = collections.Counter()
            db.execute('INSERT INTO batches VALUES (?,?,?,?,?)',
                       (last + 1, int(time.time()), identity_hash, topic, json.dumps({'running': 1})))
            db.execute('INSERT INTO batch_models VALUES (?,?)', (last + 1, MODEL))
            db.commit()
            try:
                lines = query(args.opencode, topic, recent, last)
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
                lines = []
                stats['model error: ' + type(e).__name__] += 1
            slots = proposal_slots(lines, stats)
            db.execute('INSERT INTO proposals VALUES (?,?)', (last + 1, json.dumps([s[:256] for s in lines])))
            db.commit()
            rng = random.Random(last)
            for slot, end in enumerate(endings):
                proposals = []
                if slot in slots:
                    prefix = slots[slot].split()
                    if observer and prefix[-1:] == [end]:
                        prefix.pop()
                    proposals.append(('qwen', prefix))
                for _ in range(24):
                    proposals.append(('seeded', rng.choices(allowed, k=rng.randint(1, 5))))
                for source, prefix in proposals:
                    if not 1 <= len(prefix) <= 6 or any(op not in allowed for op in prefix):
                        stats[source + ' invalid'] += 1
                        continue
                    ops = prefix + [end]
                    identity = (identity_hash, topic, ' '.join(ops))
                    if db.execute('SELECT 1 FROM cases WHERE context=? AND topic=? AND ops=?', identity).fetchone():
                        stats[source + ' duplicate'] += 1
                        continue
                    def check():
                        try:
                            if observer:
                                return picker(candidate, ops, observer)
                            reference, observed = lookup(bash, ops), lookup(candidate, ops)
                            expected = lookup_expected(ops, reference)
                            return [reference, expected, observed] if expected != observed else None
                        except EOFError as e:
                            return ['closed PTY', str(e)]
                        except TimeoutError as e:
                            return ['PTY timeout', str(e)]
                        except OSError as e:
                            if e.errno not in (errno.EIO, errno.ESRCH):
                                raise
                            return ['PTY process exited', e.errno]
                        except subprocess.TimeoutExpired:
                            return ['subprocess timeout']
                    try:
                        first = check()
                    except ValueError:
                        stats[source + ' invalid'] += 1
                        continue
                    evidence = [first, check(), check()] if first is not None else []
                    verdict = ('pass' if not evidence else 'review' if all(x == first for x in evidence)
                               else 'unstable')
                    db.execute('INSERT INTO cases VALUES (?,?,?,?,?,?)', (*identity, source, verdict, json.dumps(evidence, ensure_ascii=False)))
                    stats[source + ' ' + verdict] += 1
                    db.execute('UPDATE batches SET stats=? WHERE id=?',
                               (json.dumps(dict(stats, running=1)), last + 1))
                    db.commit()
                    break
                else:
                    stats['unfilled'] += 1
            db.execute('UPDATE batches SET stats=? WHERE id=?', (json.dumps(stats), last + 1))
            db.commit()
            print(json.dumps({'batch': last + 1, 'build': build, 'model': MODEL, 'topic': topic, 'counts': stats}))


if __name__ == '__main__':
    main()
