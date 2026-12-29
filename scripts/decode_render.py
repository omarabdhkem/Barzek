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


class Unrenderable(Exception):
    """A decoded form this module cannot name.

    Raising is the point: this module exists to compare our decode with another
    disassembler, and a fallback name makes a form it cannot express look like a
    form it can. That is how 912 words with the wrong width sat behind the
    placeholder `vector-ldr` and read as a printing gap instead of a decoder bug.
    """


def fail(variant, detail=''):
    raise Unrenderable(f'no rendering for {variant}' + (f': {detail}' if detail else ''))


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
        fail('parse', rest)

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
        if f.get('condition') not in COND:
            fail('BranchCondition', f.get('condition', '<missing>'))
        return 'b.' + COND[f['condition']]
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
        return 'ror' if f.get('rn') == f.get('rm') else 'extr'
    if variant == 'OneSource':
        return {'ReverseBits': 'rbit', 'ReverseBytesInHalfwords': 'rev16',
                'ReverseBytesInWords': 'rev32', 'ReverseBytes': 'rev',
                'CountLeadingZeros': 'clz', 'CountLeadingSignBits': 'cls'}.get(
                    f.get('operation', '')) if f.get('operation') in {
                    'ReverseBits', 'ReverseBytesInHalfwords', 'ReverseBytesInWords',
                    'ReverseBytes', 'CountLeadingZeros', 'CountLeadingSignBits'} else fail(
                    'OneSource', f.get('operation', '<missing>'))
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
        # The extend aliases come first: SBFM with immr 0 and imms 7/15/31 is
        # SXTB/SXTH/SXTW, and the unsigned pair is UXTB/UXTH (UXTW has no 32-bit
        # form because the field cannot reach bit 31).
        if immr == 0 and imms in (7, 15, 31) and (bits == 64 or imms != 31):
            return {7: 'sxtb' if signed else 'uxtb',
                    15: 'sxth' if signed else 'uxth',
                    31: 'sxtw' if signed else 'uxtw'}[imms]
        if immr == 0 and imms == bits - 1:
            return 'mov'
        # LSL is the unsigned form only: SBFM with the same fields sign-extends
        # instead of shifting in zeros, and calling it LSL is how a signed
        # insert got printed as a shift earlier in this script's life.
        if not signed and immr == imms + 1 and imms < bits - 1:
            return 'lsl'
        if imms == bits - 1:
            return 'asr' if signed else 'lsr'
        if imms >= immr:
            return 'sbfx' if signed else 'ubfx'
        return 'sbfiz' if signed else 'ubfiz'
    if variant in ('ConditionalSelect', 'ConditionalSelect32'):
        op = f.get('op')
        same = f.get('rn') == f.get('rm')
        zero = f.get('rn') == '31'
        if op == 'Csel':
            return 'csel'
        if not same:
            return {'Csinc': 'csinc', 'Csinv': 'csinv', 'Csneg': 'csneg'}.get(op) or fail(
                'ConditionalSelect', op)
        # CSINC/CSINV with Rn == Rm are the increment and invert aliases, and
        # with both of them the zero register they are CSET and CSETM.
        return {'Csinc': 'cset' if zero else 'cinc',
                'Csinv': 'csetm' if zero else 'cinv',
                'Csneg': 'cneg'}.get(op) or fail('ConditionalSelect', op)
    if variant == 'ConditionalCompare':
        return 'ccmp' if f.get('subtract') == 'true' else 'ccmn'
    if variant in ('CompareRegister', 'CompareRegister32'):
        return 'cmp'
    if variant in ('CompareImmediate', 'CompareImmediate32'):
        return 'cmn' if f.get('operation') == 'Add' else 'cmp'
    if variant == 'ExtendedArithmetic':
        subtract = f.get('subtract') == 'true'
        if f.get('set_flags') == 'true':
            # With the flags set, 31 is the zero register in the destination
            # too, which is what makes the compare aliases exist here.
            if f.get('rd') == '31':
                return 'cmp' if subtract else 'cmn'
            return 'subs' if subtract else 'adds'
        return 'sub' if subtract else 'add'
    if variant in ('AddImmediate', 'AddImmediate32'):
        # `add sp, x29, #0` is `mov sp, x29` and `add x29, sp, #0` is
        # `mov x29, sp`: the alias needs a zero immediate and SP on either side,
        # because only SP has no register form of its own to write. An ordinary
        # pair keeps the add.
        zero = i('immediate') == 0
        return 'mov' if (zero and (f.get('rd') == '31' or f.get('rn') == '31')) else 'add'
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
        if f.get('rd') == '31':
            return 'cmp'
        return 'negs' if f.get('rn') == '31' else 'subs'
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
        if f.get('invert') == 'true':
            return 'bics'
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
        return {'Lsl': 'lsl', 'Lsr': 'lsr', 'Asr': 'asr', 'Ror': 'ror'}.get(
            f.get('op', '')) or fail('VariableShift', f.get('op', '<missing>'))
    if variant == 'Adr':
        return 'adr'
    if variant == 'Adrp':
        return 'adrp'
    if variant == 'Hint':
        return {0: 'nop', 1: 'yield', 2: 'wfe', 3: 'wfi', 4: 'sev', 5: 'sevl',
                7: 'xpaclri', 25: 'paciasp', 29: 'autiasp', 32: 'bti', 33: 'bti',
                34: 'bti', 35: 'bti', 36: 'bti'}.get(i('immediate'), 'hint')
    if variant == 'Barrier':
        return {'Dmb': 'dmb', 'Dsb': 'dsb', 'Isb': 'isb'}.get(
            f.get('kind', '')) or fail('Barrier', f.get('kind', '<missing>'))
    if variant == 'Exception':
        return {'SupervisorCall': 'svc', 'Breakpoint': 'brk', 'Halt': 'hlt'}.get(
            f.get('kind', '')) or fail('Exception', f.get('kind', '<missing>'))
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
        # The letter is the access width, so a decoder that reads the wrong
        # field prints the wrong letter here and the diff sees it. That is the
        # whole point of printing it from our own width rather than from the
        # size field the way the other disassembler does.
        return ('ldr' if f.get('load') == 'true' else 'str') + {
            1: 'b', 2: 'h', 4: 's', 8: 'd', 16: 'q'}.get(width) or fail(
            'VectorLoadStore', f'width {width}')
    if variant == 'MultiplyLong':
        # UMULL/SMULL are the accumulating form with the zero register as the
        # accumulator; the subtracting forms with it are the NEG aliases.
        signed = f.get('signed') == 'true'
        subtract = f.get('subtract') == 'true'
        if f.get('ra') == '31':
            return ('smnegl' if signed else 'umnegl') if subtract else (
                'smull' if signed else 'umull')
        return {(False, False): 'umaddl', (True, False): 'smaddl',
                (False, True): 'umsubl', (True, True): 'smsubl'}[(signed, subtract)]
    if variant == 'VectorThreeSame':
        # `eor Vd, Vn, Vn` is the manual's `mov Vd, Vn`: exclusive-or of a value
        # with itself is the value, and the disassembler prints the alias.
        if f.get('op') == 'Eor' and f.get('rn') == f.get('rm'):
            return 'mov'
        return {'Eor': 'eor', 'Orr': 'orr', 'And': 'and', 'Bic': 'bic', 'Add': 'add',
                'Sub': 'sub', 'CompareEqual': 'cmeq',
                'CompareGreaterEqualUnsigned': 'cmhs', 'CompareGreaterUnsigned': 'cmhi',
                'UnsignedMax': 'umax', 'UnsignedMin': 'umin',
                'SignedSaturatingAdd': 'sqadd', 'UnsignedSaturatingAdd': 'uqadd',
                'SignedShiftLeft': 'sshl'}.get(f.get('op', '')) or fail(
                    'VectorThreeSame', f.get('op', '<missing>'))
    if variant == 'VectorDuplicate':
        return 'dup'
    if variant == 'FpMove':
        # All four operand classes print as `fmov`. Which register files the two
        # fields name and how many bytes move stay in the line, so a row keyed on
        # the wrong fields shows up as a disagreement rather than as a name.
        return 'fmov'
    if variant == 'VectorModifiedImmediate':
        # The decoder keeps only the expanded pattern, so MOVI and MVNI are the
        # same variant here; the mnemonic this prints is the one the majority of
        # that class carries, and the pattern is in the line for the diff to see.
        return 'movi'
    fail(variant)
