"""Render one decoded instruction in the manual's syntax.

`decode_words` prints each word with the decoder's own fields; this module turns
those fields into the mnemonic the ARM Architecture Reference Manual gives the
encoding, aliases included - `sub xd, xzr, xm` is `neg`, `ands xzr, ...` is
`tst`, `ubfm` with a field that starts at zero is `lsl`. The point is to compare
like with like against another disassembler: a class that is only a naming
difference is not a finding, and separating the two is what makes the report
readable.

Aliases this module has not learned show up as the base mnemonic, which is why a
class list is read as "aliases first, disagreements second".
"""

import re

COND = {'Eq': 'eq', 'Ne': 'ne', 'Cs': 'hs', 'Cc': 'lo', 'Mi': 'mi', 'Pl': 'pl',
        'Vs': 'vs', 'Vc': 'vc', 'Hi': 'hi', 'Ls': 'ls', 'Ge': 'ge', 'Lt': 'lt',
        'Gt': 'gt', 'Le': 'le', 'Al': 'al', 'Nv': 'nv'}


def parse(rest):
    m = re.match(r'(\w+)(?: \{(.*)\})?$', rest.strip())
    if not m:
        return None, {}
    variant = m.group(1)
    fields = m.group(2) or ''
    f = {}
    for key, val in re.findall(r'(\w+): ([^,}]+)', fields):
        f[key] = val.strip()
    return variant, f


def mnemonic(rest):
    variant, f = parse(rest)
    if variant is None:
        return '?parse'

    def i(k, d=0):
        try:
            return int(f.get(k, d))
        except ValueError:
            return d

    w = f.get('wide')
    wide = (w == 'true') if w is not None else True
    width = i('width', 8)

    if variant in ('LoadStorePair', 'VectorLoadStorePair'):
        return 'ldp' if f.get('load') == 'true' else 'stp'
    if variant in ('Load', 'Store', 'LoadSized', 'StoreSized'):
        signed = f.get('signed') == 'true'
        base = 'ldr' if variant.startswith('Load') else 'str'
        if signed:
            return base + {1: 'sb', 2: 'sh', 4: 'sw'}.get(width, '')
        return base + {1: 'b', 2: 'h'}.get(width, '')
    if variant == 'LoadStoreIndexed':
        load = f.get('load') == 'true'
        signed = f.get('signed') == 'true'
        if f.get('mode') in ('PreIndex', 'PostIndex'):
            base = 'ldr' if load else 'str'
        else:
            base = 'ldur' if load else 'stur'
        if signed and load:
            return base + 's' + {1: 'b', 2: 'h', 4: 'w'}.get(width, '')
        return base + {1: 'b', 2: 'h'}.get(width, '')
    if variant == 'LoadStoreRegisterOffset':
        load = f.get('load') == 'true'
        signed = f.get('signed') == 'true'
        if signed and load:
            return 'ldrsw' if width == 4 else 'ldrs' + {1: 'b', 2: 'h'}.get(width, '')
        return ('ldr' if load else 'str') + {1: 'b', 2: 'h'}.get(width, '')
    if variant == 'BranchCondition':
        return 'b.' + COND.get(f.get('condition', ''), '?cond')
    if variant in ('CompareBranch', 'CompareBranch32'):
        return 'cbnz' if f.get('nonzero') == 'true' else 'cbz'
    if variant == 'TestBitBranch':
        return 'tbnz' if f.get('nonzero') == 'true' else 'tbz'
    if variant == 'Branch':
        return 'b'
    if variant == 'BranchLink':
        return 'bl'
    if variant == 'BranchRegister':
        return 'br'
    if variant == 'BranchLinkRegister':
        return 'blr'
    if variant == 'Return':
        return 'ret'
    if variant == 'Divide':
        return 'sdiv' if f.get('signed') == 'true' else 'udiv'
    if variant in ('MultiplyAdd', 'MultiplyAdd32'):
        return 'mul' if i('ra', 31) == 31 else 'madd'
    if variant in ('MultiplySub', 'MultiplySub32'):
        return 'mneg' if i('ra', 31) == 31 else 'msub'
    if variant == 'MultiplyHighUnsigned':
        return 'umulh'
    if variant in ('Extract', 'Extract32'):
        return 'extr'
    if variant == 'OneSource':
        return {'ReverseBits': 'rbit', 'ReverseBytesInHalfwords': 'rev16',
                'ReverseBytesInWords': 'rev32', 'ReverseBytes': 'rev',
                'CountLeadingZeros': 'clz', 'CountLeadingSignBits': 'cls'}.get(
                    f.get('operation', ''), '?onesource')
    if variant == 'Bitfield':
        bits = 64 if wide else 32
        immr, imms = i('immr'), i('imms')
        op = f.get('op')
        signed = op == 'Signed'
        insert = op == 'Insert'
        if insert:
            if f.get('rn') == '31':
                return 'bfc'
            if imms < immr:
                return 'bfi'
            return 'bfxil'
        if immr == 0:
            if imms == 7:
                return 'sxtb' if signed else 'uxtb'
            if imms == 15:
                return 'sxth' if signed else 'uxth'
            if imms == 31 and bits == 64:
                return 'sxtw' if signed else 'uxtw'
        if imms == bits - 1 and immr == 0:
            return 'mov'
        if immr == imms + 1:
            return 'lsl'
        if imms == bits - 1:
            return 'asr' if signed else 'lsr'
        if imms >= immr:
            return 'sbfx' if signed else 'ubfx'
        return 'sbfiz' if signed else 'ubfiz'
    if variant in ('ConditionalSelect', 'ConditionalSelect32'):
        return 'csel-alias' if (f.get('rn') == '31' or f.get('rm') == '31') else 'csel'
    if variant == 'ConditionalCompare':
        return 'ccmp'
    if variant in ('CompareRegister', 'CompareRegister32'):
        return 'cmp'
    if variant in ('CompareImmediate', 'CompareImmediate32'):
        return 'cmn' if f.get('operation') == 'Add' else 'cmp'
    if variant == 'ExtendedArithmetic':
        # Rd = 31 in this form is SP, not a discard, so there is no cmp alias.
        return 'sub' if f.get('subtract') == 'true' else 'add'
    if variant in ('AddImmediate', 'AddImmediate32'):
        return 'mov' if (f.get('rn') == '31' and i('immediate') == 0) else 'add'
    if variant in ('SubImmediate', 'SubImmediate32'):
        return 'sub'
    if variant in ('AddsImmediate', 'SubsImmediate', 'AddsImmediate32', 'SubsImmediate32'):
        return 'adds' if variant.startswith('Adds') else 'subs'
    if variant in ('Add', 'AddShifted', 'AddShifted32'):
        return 'mov' if (variant == 'Add' and f.get('rn') == '31') else 'add'
    if variant in ('Sub', 'SubShifted', 'SubShifted32'):
        return 'neg' if f.get('rn') == '31' else 'sub'
    if variant in ('Adds', 'Adds32'):
        return 'cmn' if f.get('rd') == '31' else 'adds'
    if variant in ('Subs', 'Subs32'):
        return 'cmp' if f.get('rd') == '31' else 'subs'
    if variant in ('And', 'And32', 'AndImmediate', 'AndImmediate32'):
        return 'bic' if f.get('invert') == 'true' else 'and'
    if variant in ('Orr', 'Orr32'):
        if f.get('invert') == 'true':
            return 'orn'
        if f.get('rn') == '31' and f.get('rm') == '31':
            return 'mov'
        return 'orr'
    if variant in ('OrrImmediate', 'OrrImmediate32'):
        return 'mov' if f.get('rn') == '31' else 'orr'
    if variant in ('Eor', 'Eor32'):
        return 'eon' if f.get('invert') == 'true' else 'eor'
    if variant in ('EorImmediate', 'EorImmediate32'):
        return 'eor'
    if variant in ('AndsShifted', 'AndsImmediate'):
        return 'tst' if f.get('rd') == '31' else 'ands'
    if variant in ('MovKeep', 'MovKeep32'):
        return 'movk'
    if variant in ('MovZero', 'MovRegister', 'MovRegister32', 'MovImmediate', 'MovImmediate32'):
        return 'mov'
    if variant == 'Lsl':
        return 'lsl'
    if variant == 'Lsr':
        return 'lsr'
    if variant == 'Asr':
        return 'asr'
    if variant == 'VariableShift':
        return {'Lsl': 'lsl', 'Lsr': 'lsr', 'Asr': 'asr', 'Ror': 'ror'}.get(f.get('op', ''), '?vshift')
    if variant == 'Adr':
        return 'adr'
    if variant == 'Adrp':
        return 'adrp'
    if variant == 'Hint':
        return {0: 'nop', 1: 'yield', 2: 'wfe', 3: 'wfi', 4: 'sev', 5: 'sevl',
                7: 'xpaclri', 25: 'paciasp', 29: 'autiasp', 32: 'bti', 33: 'bti',
                34: 'bti', 35: 'bti', 36: 'bti'}.get(i('immediate'), 'hint')
    if variant == 'Barrier':
        return 'barrier'
    if variant == 'Exception':
        return 'svc'
    if variant == 'CompareAndSwap':
        return 'cas'
    if variant == 'Swap':
        return 'swp'
    if variant == 'LoadExclusive':
        return 'ldxr'
    if variant == 'StoreExclusive':
        return 'stxr'
    if variant == 'ReadSystemRegister':
        return 'mrs'
    if variant == 'WriteSystemRegister':
        return 'msr'
    if variant == 'DataCacheZero':
        return 'dc'
    if variant == 'VectorLoadStore':
        return 'vector-ldr'
    if variant in ('VectorDuplicate', 'VectorThreeSame', 'VectorModifiedImmediate', 'MultiplyLong'):
        return 'vector-other'
    return '?' + variant
