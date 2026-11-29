# Third-round language audit

The comparison starts at ee9287c. The native reference is GNU Bash 5.3.20(1)-release on arm64 macOS. The GNU 5.3 sources used for the grammar, data expansion, arithmetic and pattern interpretation are `parse.y` (including `read_token_word` and `gather_here_documents`), `subst.c` (`parameter_brace_expand`, `parameter_brace_substring` and `string_list_dollar_star`), `expr.c` (`expr_streval`), and `lib/glob/sm_loop.c` and `strmatch.c`. The local compatibility guide defines the data-only contract for stored indexed subscripts, the supported text encoding, and the platform collation contract. The native executable determines observable output when a report and the GNU implementation disagree.

“Fixed” identifies a changed path. “Partial” identifies the specific remaining case. “Open” records a source finding or compatibility gap without claiming a fix. “Retain” records a design or reference decision. Wide-input benchmarks use ordinary bounded scripts. Stack, input ownership, and data boundaries also receive static inspection.

## Parser and input

| ID | Disposition and evidence |
|---|---|
| R3-PARSE-01 | Fixed. The joined lexer receives the physical extents of collected here-documents. A parser-only test inspects the two commands and their redirect after a joined alias; it never executes the input. |
| R3-PARSE-02 | Runtime change. Parsed Word parts share storage. Iterative release handles the last stored reference. See the runtime review for limits and tests. |
| R3-PARSE-03 | Fixed. Function rendering compares the last token in physical coordinates to the here-document extent. The declaration witness checks the body text appears once after another alias has expanded. |
| R3-PARSE-04 | Fixed for the measured case stream. The case reader returns the pending esac delimiter. Single and multiline arms validate independently while the input reader preserves fd 0 ownership. |
| R3-PARSE-05 | Fixed for the measured body lines. Independent command validation admits a closing spelling in an ordinary argument. Inner if and here-document fragments can complete without revisiting the outer prefix. |
| R3-PARSE-06 | Improved above 128 KiB. The fragment survives a reader refill. The benchmark sources a function with hundreds of inner conditionals above the old threshold. |
| R3-PARSE-07 | Improved with a live, unused alias. Only a line containing a potential alias spelling falls back to the full grammar. A regression also uses an alias as the real closing brace. |
| R3-PARSE-08 | Fixed. The braced substitution reader verifies a possible closing brace against the grammar when a group opener appeared in a function header. |
| R3-PARSE-09 | Fixed. Pretty-printing a background condition retains the background separator and produces rereadable syntax. |
| R3-PARSE-10 | Fixed for ordinary substitutions, backquotes, and braced captures. Non-POSIX reads retain the original spelling and physical line, reuse the parsed AST while the alias table is identical, and reparse when definitions change. POSIX and substitutions inside a masked alias retain their read-time AST. Alias changes on substitutions with externally owned here-documents remain limited to preserve data ownership. |
| R3-PARSE-11 | Fixed. The last pending document in a command substitution can end on a physical delimiter immediately followed by its closing parenthesis. The parser retains the actual closer and reports a warning. Normal lines containing a delimiter prefix remain body text. |
| R3-PARSE-12 | Fixed. Ordinary alias edits map token positions back to source offsets. Joined replacements retain one location marker for each original physical newline, including when the replacement inserts additional command lines. |
| R3-PARSE-13 | Retain physical-stack protection. Function and eval recursion use the runtime stack; a fixed count from Bash is not a portable capacity. See runtime review. |
| R3-PARSE-14 | Partial. Independently valid commands followed by another and/or operator can extend the same pending list. A conditional operand split across escaped newlines still relies on ordinary parsing. |
| R3-PARSE-15 | Improved. Short alias chains inspect the frame vector. Longer chains maintain an active-name hash set for cycle checks. A separate masked-table copy is used only for nested parser entry. |
| R3-PARSE-16 | Improved. A literal hash embedded in a word can follow the ordinary replacement path. Actual token-start comments, a partial lexical word, and trailing operators which can absorb the following bytes retain suffix relexing. |
| R3-PARSE-17 | Fixed for a brace-tilde move operand. The source trailing move marker is removed before the ordinary redirect diagnostic. |
| R3-PARSE-18 | Fixed terminal status. A malformed multiline compound stops with 2. Bash executes a detached line before failing at fi. Tonari discards the invalid compound atomically. The old regression now checks the resulting status and empty output. |
| R3-PARSE-19 | Open. The prompt escape table and the lexer of a nested backquote decode different layers of backslashes. Ordinary nested prompt escape coverage remains in the second-round suite. |
| R3-PARSE-20 | Fixed. A braced command substitution can end immediately after a completed compound. The grammar confirms the preceding list before accepting this boundary. |
| R3-PARSE-21 | Retain original physical line tracking. GNU command substitution applies context-specific adjustments. Same-command cases should be compared independently before adding any line offset. |
| R3-PARSE-22 | Open presentation difference. The formatter tracks then/do/else depth, while brace groups retain original layout. Formatting and rereadability are separate checks. |
| R3-PARSE-23 | Fixed. History designator words use space, tab and newline as delimiters. Nonbreaking and ideographic spaces remain part of the original word. |
| R3-PARSE-24 | Improved. Ordinary grammar errors carry their parser line and a bounded spelling of the pending token. String, script, source and stdin diagnostics include it. Lexer-only and incomplete productions can still report their opening unit. |
| R3-PARSE-25 | Retain source spelling of BASH_COMMAND. Locations can refer to original source slices. GNU normalizes ANSI-C quoted words in some diagnostics. |
| R3-PARSE-26 | Open. The lexer collects pending documents before the reader reports invalid surrounding syntax. Interactive recovery needs a prompt-level input boundary witness. |
| R3-PARSE-27 | Fixed. GNU rejects a bare condition word followed immediately by a newline. A complete unary/binary test may span a newline before && or ]]. The fixed and rejected tests both have direct GNU witnesses. |
| R3-PARSE-28 | Fixed. A completed early-closer here-document emits the warning after successful collection. The adjacent-delimiter form also reports the expected physical terminator. |
| R3-PARSE-29 | Retain original function text where available. The supported declaration contract includes reparsing with the same behavior. Formatting is source-preserving. |
| R3-PARSE-30 | Fixed. Prefix position after time or negation recognizes indexed assignments. A preceding command word keeps the same spelling an argument. |
| R3-PARSE-31 | Open diagnostic detail. The ambiguous descriptor target path currently reports the expanded operand. GNU can report the descriptor variable in this branch. |
| R3-PARSE-32 | Retain finite grammar and arithmetic guards. The grammar and arithmetic AST still have distinct stack costs. |
| R3-PARSE-33 | Open performance. The masked-table cache keys a weak table identity, alias name and active frame sequence. Alternating names miss the single entry. |
| R3-PARSE-34 | Open performance. probe_list clones tokens and spans to validate ambiguous closers. Narrow grammar probes preserve diagnostics for normal reads. |
| R3-PARSE-35 | Open performance. Prompt preprocessing may decode an escape both while locating ranges and during expansion. A general cache must preserve per-render dynamic time and prompt state. |
| R3-PARSE-36 | Partial. Alias rewriting now retains physical source mapping and registers existing document body ranges for the joined scan. Other nested lexer context still uses scoped source-address tables. |
| R3-PARSE-37 | Retain separate syntactic callers until quote, assignment, and named-home handling can share differential tests. The suffix scanner and account resolver have different responsibilities. |
| R3-PARSE-38 | Open maintainability. parameter_word still accepts flags for quoting, pattern separators, assignment, and first-slash handling. These dimensions affect how literal markers survive. |
| R3-PARSE-39 | Retain layered fast paths. The file reader can update an existing scalar directly. The general parser still has to produce a proper AST. |
| R3-PARSE-40 | Retain separate outputs. Pretty output must parse again, while history preserves comment/recall behavior. Both newline-handling paths have dedicated fixes. |
| R3-PARSE-41 | Open invariant. ArrayItems derives the removable name-and-index prefix from parser-assigned byte lengths. An invariant check remains in the conversion. |
| R3-PARSE-42 | Partial architecture. Streaming input retains independent fragments and here-document continuation state. The ordinary parser verifies complete physical units. This is not a retained AST/token parser for every unfinished production. |

## Expansion and arithmetic

| ID | Disposition and evidence |
|---|---|
| R3-WORD-01 | Fixed special parameters and builtin recovery. Stored data can read status, process identities, flags and positional parameters. An unsupported stored command operation still receives the documented data-only diagnostic. The unset builtin can return failure without discarding the rest of the input unit for that rejection. |
| R3-WORD-02 | Fixed numeric-reference reads. Stored-index evaluation carries the arithmetic failure into the expansion error together with the expression text. |
| R3-WORD-03 | Fixed ordinary nameref reads. Out-of-range target reads warn and produce an absent value. Nounset then applies to the read. Cyclic names use the session warning path. |
| R3-WORD-04 | Partial. Plain missing variables and empty stored array operands skip substitution, case, trim and slice work. More complex computed element references still require a subject snapshot before early return. |
| R3-WORD-05 | Fixed for the native 28-cell parameter matrix. Modified quoted @ fields retain separate argv elements and use the current IFS when assigned to a scalar. Unquoted trim and @Q use IFS, while unquoted replacement, case conversion and slicing join with spaces. The default operand keeps the ordinary @ scalar join. |
| R3-WORD-06 | Fixed. Arithmetic reads of absent entries in an initialized array produce zero under nounset. Missing arrays still use the unbound-variable diagnostic. |
| R3-WORD-07 | Fixed numeric index provenance. Previously expanded arithmetic treats a remaining dollar expression in a numeric index as invalid. Recursively read variable text and stored names retain their data-only evaluator. |
| R3-WORD-08 | Fixed for direct unset and command unset. The reader marks a source array reference, and pre-dispatch word expansion retains the marker for a single result. Unset treats the associative key as data and sends an already expanded numeric expression straight to arithmetic. Stored operands retain their separate data-only evaluator. GNU execute_cmd.c fix_arrayref_words and builtins/common.c builtin_arrayref_flags describe these different input paths. |
| R3-WORD-09 | Improved. An absent required unquoted top-level literal rules out a match before entering the non-ASCII native-boundary fallback. Folded expressions and complex groups still have separate paths. |
| R3-WORD-10 | Fixed. The decimal scalar fast path for underscore consults the last command argument. Other arithmetic reads already use the dynamic scalar path. |
| R3-WORD-11 | Partial. Numeric nameref errors retain the expression, and unbound array arithmetic names the base. Exact GNU error token and prefix text still vary by arithmetic context. |
| R3-WORD-12 | Fixed. Indirect numeric targets preserve the actual typed evaluation error. A normalized negative result uses ordinary relative-index resolution and produces the absent-value/default behavior. Canonical decimal checks also preserve octal semantics. |
| R3-WORD-13 | Partial. Ordinary nameref reads and rejected stored builtin data now have distinct recovery. Direct substitution, assignment, and builtin arguments still have other recovery branches. |
| R3-WORD-14 | Fixed simple prefix shadows for a nameref to a scalar and element zero of a prefixed binding. The expansion looks up the pending binding before the session snapshot. |
| R3-WORD-15 | Fixed for undeclared and declared-but-uninitialized arrays. A genuine initialized empty array remains zero under nounset. |
| R3-WORD-16 | Fixed. The length of an absent indexed target reached through a nameref can be zero when the target array is initialized. |
| R3-WORD-17 | Fixed. Case conversion applies to lower/uppercase characters. A titlecase Unicode character survives a transformation. |
| R3-WORD-18 | Fixed. Positional star expansion gets its join separator from the bound shell IFS, including during temporary prefix construction. |
| R3-WORD-19 | Retain temporary assignment isolation. The existing expansion tests cover updates to a pending binding. A write to an unrelated variable already reaches the session. GNU also changes the outer variable when a temporary prefix shadows that same counter. |
| R3-WORD-20 | Fixed with VAR-22. Read and printf validate the source target shape, then evaluate the numeric index once when assigning. The status parameter and post-increment select the GNU element. An out-of-range relative subscript reports bad array subscript with status 1. |
| R3-WORD-21 | Cross-domain examples. Parent and builtin inventories cover the reported diagnostics and declaration behavior. There is no additional expansion primitive in this item. |
| R3-WORD-22 | Retain measured arithmetic paths. Repeated handles common variable and length comparisons. The ordinary evaluator still expands complex dollar expressions on each iteration. |
| R3-WORD-23 | Improved. Simple decimal-bound slices borrow the subject. Cached character counts establish direct offsets for stored ASCII strings. Mixed-width subjects still resolve character boundaries by traversal. |
| R3-WORD-24 | Open performance. Arithmetic fallback still matches operators from source spelling and may format an indexed variable name. Precompiled expressions and indexed decimal reads avoid some of this work. |
| R3-WORD-25 | Open performance. Sibling expansion is lazy, but a generated product still copies the prefix/suffix parts and allocates result strings. |
| R3-WORD-26 | Partial. The underscore lookup and arithmetic whitespace recognition are corrected in specialized paths. General evaluation, repeated plans and scalar fast paths still coexist. |
| R3-WORD-27 | Retain the data-only operation set. Sharing a normal expansion evaluator would need an explicit capability contract for stored names. Some modifier implementations still duplicate work. |
| R3-WORD-28 | Partial. The temporary IFS join rule is corrected. Name recognition and immutable word joining still have separate callers. |
| R3-WORD-29 | Partial. Numeric arithmetic now distinguishes already-expanded input from stored subscript spelling. Associative quoting paths still encode different context rules. |
| R3-WORD-30 | Partial. Nounset length handling was corrected on initialized indexed targets and uninitialized arrays. Stored arithmetic parameter lengths and ordinary word lengths retain different entry points. |
| R3-WORD-31 | Open maintainability. Failure::write maps a static session diagnostic into the typed arithmetic readonly failure. |

## Pattern matching and conditional expressions

| ID | Disposition and evidence |
|---|---|
| R3-PAT-01 | Improved. Nested repetitions reuse the endpoints for each branch and input offset within a match. The cache has a fixed total budget. The bounded benchmark measures matching through a real conditional. |
| R3-PAT-02 | Fixed. Literal parentheses inside an extglob alternative balance before the alternative separator or outer close. Both the literal-parenthesized branch and a following alternative match GNU. |
| R3-PAT-03 | Fixed. has_group skips escaped bytes. Generated literal operator text does not enter pathname expansion merely because it precedes an opening parenthesis. |
| R3-PAT-04 | Mitigated. Before native regcomp and before running a cached regexec the shell checks physical headroom against a reserve proportional to ERE groups and branching/repetition operators. Escaped and bracketed symbols do not count. The reserve is a conservative estimate; libc has no portable internal stack-usage API. |
| R3-PAT-05 | Improved. Scanning an incomplete POSIX bracket-list member stops at the next list delimiter. Repeated openers no longer scan the complete suffix for every candidate. |
| R3-PAT-06 | Improved. Homogeneous @, + and * wrappers around an unambiguous complete expression are reduced to one wrapper before recursive compilation. Other group grammars retain the nesting and physical stack guards and can fall back to literal matching. |
| R3-PAT-07 | Fixed. A literal closing bracket in the single-character collating element remains valid. The superficially similar equivalence-class spelling follows ordinary list parsing. The native Bash comparison gives false/true, respectively. |
| R3-PAT-08 | Fixed using the native equivalence class in addition to exact matching, as in the GNU smatch.c fnmatch fallback. Darwin en_US.UTF-8 matches a/A/à/á in the a class. Static Linux musl and glibc expose different en_US tables; both match only a among these inputs in C. |
| R3-PAT-09 | Improved. A non-pathname pattern with a terminal backslash and custom bracket syntax retains its compiled bracket matcher. Native fallback quoting remains available for other patterns. Filesystem terminal-escape behavior is separate. |
| R3-PAT-10 | Retain native enumeration for explicit unsorted order. Bash can build its list in reverse readdir order. Normal Linux pathname sorting remains byte ordered. |
| R3-PAT-11 | Fixed. Parameter ranges refresh the effective collation at use, and pathname expansion scopes its active range handle to the effective locale. Tests compare an inline assignment against a preceding assignment under the same libc. |
| R3-PAT-12 | Retain declared UTF-8 shell text model. Byte, code-point, OS-regex and path handling can differ in C locale. Normal filename ordering has a separate platform contract. |
| R3-PAT-13 | Open representation limit. A C-locale regex capture may end inside UTF-8, and the Rust string range cannot represent an isolated byte fragment. |
| R3-PAT-14 | Retain the reachable-end interpretation for nullable groups. GNU gives context-dependent answers for some combinations of empty alternatives and wildcards. |
| R3-PAT-15 | Retain literal fallback for a malformed group. An unclosed extglob should not silently match an arbitrary remainder. |
| R3-PAT-16 | Retain reparsing GLOBIGNORE under current options on assignment. This follows the active setting and also avoids stale behavior on reassignment. |
| R3-PAT-17 | Retain the stored-data subscript contract. Test-variable operands use data-only evaluation. A command substitution provided in the string is outside that contract. |
| R3-PAT-18 | Open performance. The bulk prefix/suffix matcher still excludes some single-character collating and equivalence elements, consistent with the incomplete locale support in PAT-08. |
| R3-PAT-19 | Open performance. Prefix-independent patterns can return all possible ends. General suffix trims still test candidate cut positions. |
| R3-PAT-20 | Open performance. quote_regex scans the accumulated buffer to recover bracket context across quoted pieces. |
| R3-PAT-21 | Fixed in resolve_names. The cache stores the requested locale names separately from the C-locale fallback handle. Repeated identical unavailable names now reuse the fallback. |
| R3-PAT-22 | Retain separate caches for different outputs. AST conditional matchers, global regex cache and pathname enumeration have different owners. Range-mode key consistency remains tied to PAT-11. |
| R3-PAT-23 | Partial. Real group recognition now handles escapes. Magic recognition for pathname, replacement, and bracket contexts still differs by design. |
| R3-PAT-24 | Open configuration issue. Scoped session locales coexist with a process-default localized path. Consolidation requires passing the range and character configuration through each caller. |
| R3-PAT-25 | Retain distinct ASCII paths. Byte range matching, case mapping and fixed-literal matching consume different representations. No common faster implementation was established. |

## Second opinion cross-check

These IDs name the Gemini report entries. Ordinary parser and expansion witnesses were run independently with private HOME and cwd. A claim of a measured speedup is limited to the workloads below. Other performance entries describe inspected opportunities.

| ID | Disposition and evidence |
|---|---|
| A-BUG-01 | Fixed. The arithmetic delimiter scanner traverses quoted/escaped material and nested substitutions. An associative key containing a closing parenthesis evaluates to 5 in both shells. |
| A-BUG-02 | Fixed. The shared-offset stdin shortcut trims shell blanks. A colon followed by CR identifies a different command and produces status 127 in both shells. |
| A-BUG-03 | Fixed for braced substitutions under PARSE-08/20. Grammar lookahead at brace boundaries handles function and compound prefixes. |
| A-BUG-04 | Reject proposed Bash behavior. GNU 5.3.20 expands the replacement tilde and removes the unquoted backslash from the replacement word in the reported double-quoted examples. |
| A-BUG-05 | Changed. Here-document backquotes now use their ordinary unquoted backquote-escape context. The outer document still performs the prescribed expansion operations. |
| A-BUG-06 | Fixed. Delimiter scanning preserves the spelling of a nested substitution with its internal whitespace and quotes. The unquoted body still expands. |
| A-BUG-07 | Fixed bracket-aware slice scanning, including colons/question marks and escaped quote characters inside array indices. GNU itself treats an unparenthesized colon in a bare associative key as a substring delimiter. Tonari also accepts that natural key spelling. |
| A-BUG-08 | Fixed. The continuation joiner includes replacement and case-modification operators. A split double slash performs global substitution in both shells. |
| A-BUG-09 | Fixed. Non-POSIX indirect argument-count expansion can have a default modifier and resolve to the final position. |
| A-BUG-10 | Fixed. A continued assignment name uses its logical length for the tilde prefix check. The result is the private HOME in both shells. |
| A-BUG-11 | Reject both suggested changes. GNU 5.3.20 prints POSIX timing for time with a double-dash argument, and rejects the empty timed command directly before a case arm separator. |
| A-BUG-12 | Fixed. Normal for/select accept brace bodies. A standalone semicolon after a newline-separated loop variable is a syntax error with status 2. |
| A-BUG-13 | Fixed. Nested substitutions in a one-command function wrapper use the outer source-line map. |
| A-BUG-14 | Partial. The ordinary non-POSIX substitution now re-evaluates live aliases. An alias which alone reveals the syntactic extent of a nested case still depends on the scanner’s read-time group hint. |
| A-BUG-15 | Fixed. Tab-stripping here-document aliases with a trailing blank can expand the delimiter alias. |
| A-BUG-16 | Reject reported expected output. The final backslash on a final physical line is retained by actual Bash. The continued-newline case has different semantics. |
| A-BUG-17 | Fixed with WORD-01. The data evaluator shares status, PID and flag spelling with execute::parameter. |
| A-BUG-18 | Fixed. Repeated arithmetic comparisons trim exactly the whitespace consumed by the ordinary arithmetic scanner. |
| A-BUG-19 | Partial. A coprocess cannot be a function body, and select/conditional keywords are protected while parsing a body. Source locations for attached redirections still have distinct coverage from the function declaration text. |
| A-BUG-20 | Completion owner. The working revision produces both words for a simple brace list, matching GNU. Nonwhitespace IFS splitting has separate word-expansion coverage. |
| A-BUG-21 | Fixed. History word splitting preserves Unicode blanks, and history folding inspects the next non-newline word before inserting a semicolon ahead of in. |
| A-BUG-22 | Partial. Whole-string group shortcut is suppressed when history recording/expansion is active. Group source file offsets are committed on execution; explicit command-number equivalence needs additional history coverage. |
| B-BUG-01 | Fixed. Indirect modifiers on a nameref operate on its target name. Native comparison of default, trim and uppercase yields the same target spelling. |
| B-BUG-02 | Fixed for scalar modifiers. A nameref to all elements joins the subject using the current IFS. Plain quoted expansion still exposes separate fields. |
| B-BUG-03 | Fixed for ordinary and indirect numeric modifiers. A leading zero or an overflow-length digit string reaches arithmetic rather than bypassing validation as a decimal index. |
| B-BUG-04 | Reject proposed change. Bash 5.3.20 returns an empty successful string when a positive offset exceeds the subject length, even with negative length. At the final boundary a negative endpoint can still be invalid. Existing UTF-8 endpoint tests cover this distinction. |
| B-BUG-05 | Reject range rule as a Bash parity change. The reported mixed-case ranges use folded endpoints in GNU 5.3.20 on this host as well. |
| B-BUG-06 | Reject blanket prohibition on leading-dot alternatives. GNU matches an explicitly written dot after entering such an alternative. Directory and literal-prefix conditions still matter. |
| B-BUG-07 | Fixed. An implicit whitespace element separator participates in ordinary IFS delimiter grouping. This avoids an extra empty field between a trailing blank and a leading nonblank delimiter. |
| B-BUG-08 | Fixed. The Bash word class accepts letters, digits and underscore through a compiled class. It does not depend on the host fnmatch extension. |
| B-BUG-09 | Fixed with PAT-08. Native equivalence works through the bracket matcher. The output of a locale supplied by libc varies between static musl, glibc and Darwin. |
| B-BUG-10 | Reject the claimed Bash result for the reported bracket expression. The host GNU binary's regexp also interprets the caret as a negation, matching b and the caret while rejecting a. |
| B-BUG-11 | Fixed account recognition. A directory-stack subscript consists entirely of digits after its optional sign. Mixed digit-leading login names reach account lookup. |
| B-BUG-12 | Partial. A named file with an unsupported transform and set subject fails with status 1 in both shells. The separate command-string recovery/diagnostic remains mode-specific. |
| B-BUG-13 | Reject generalized empty-subject replacement rule. Actual Bash leaves the reported empty prefix match unchanged, just as Tonari does. Suffix replacement and literal-star patterns have separate behavior. |
| B-BUG-14 | Fixed. A modified star expansion captures its join separator while resolving the word. A later arithmetic assignment to IFS cannot change the earlier result. |
| B-BUG-15 | Fixed. Compiled bracket expressions retain their own terminal-backslash handling before the native fallback. |
| B-BUG-16 | Fixed. The nested wrapper shortcut excludes a bracket opener. The ordinary fallback compares the malformed expression literally as GNU does. |
| B-BUG-17 | Split finding. GNU 5.3.20 source recognizes nosort; native ordinary checks for the none spelling produce sorted names. The metadata fallback for broken directory links is independent. |
| B-BUG-18 | Fixed the generated punctuation path. A generated underscore or hyphen now participates in adjacent parameter spelling. The leading-plus numerical example is a reference contradiction: GNU also prints unpadded decimal values. |
| B-BUG-19 | Fixed. The AST records whether a diagnostic operand was supplied, including an explicitly empty word. Only an omitted operand uses the default text. |
| B-BUG-20 | Fixed with PAT-11. Inline and separate locale assignments agree on each runtime. The named locale tables are host dependent. |
| B-BUG-21 | Partial with WORD-14. Temporary scalar and element-zero bindings are visible through namerefs; array-wide attributes and special arrays still have separate lookup paths. |
| B-BUG-22 | Split finding. GLOBIGNORE now starts nesting at an extglob operator. POSIX tilde expansion avoids doubling a root slash. Direct POSIX HOME assignment was checked against the reference; cached GNU tilde-directory state can affect the expected spelling. |
| B-BUG-23 | Reject the blanket change. GNU 5.3.20 produces different traversal orders/sets for a leading recursive component and an explicit dot-slash recursive component in the ordinary symlink fixture, matching Tonari. |

| Performance ID | Result of implementation inspection |
|---|---|
| Y-PERF-01 | Partial. Streaming fragment validation avoids a full reparse for completed nested commands. The seekable lookahead still uses speculative boundaries and a deferred candidate. |
| Y-PERF-02 | Open. The ordered alias table provides predictable listing order. Replacing it globally would need end-to-end lookup, mutation, and sorted-list benchmarks. |
| A-PERF-01 | Improved under PARSE-04–07. The large prefix now receives UTF-8 validation and a full parse at synchronization boundaries. Individual new lines are checked as they arrive. |
| A-PERF-02 | Partial. Shared Word parts reduce deep AST cloning. Statement/Location and buffered token sizes still affect memory traffic. The reports did not measure a representation change for those structs. |
| A-PERF-03 | Retain the non-seekable reader's ownership rule. Bulk reads may take data that the following builtin or external command must receive on fd 0. The shared-stdin regression checks the actual record. |
| A-PERF-04 | Open. validate_tail constructs a short-lived reader, while parse_buffered assembles its own source. Buffer caches cover successful paths. |
| A-PERF-05 | Implemented. Plain UTF-8 runs copy across complete codepoint boundaries, including immediately next to expansions. Parser unit and end-to-end tests cover multibyte text. |
| A-PERF-06 | Improved with PARSE-15/16. Deep chain membership is indexed. Embedded word hashes no longer force suffix relexing. Nested alias masking retains a bounded cache. |
| A-PERF-07 | Open. The immutable expression plan excludes some unary and array operations. Numeric data/index provenance must survive any broader compilation. |
| A-PERF-08 | Implemented for quoted, unstripped documents. The collector scans the original slice through its delimiter and copies the complete body once. Continuation, tab stripping and incomplete input retain their dedicated logic. |
| A-PERF-09 | Open. ANSI and subscript scanners have incremental character pushes at locations where quote/substitution syntax changes behavior. |
| A-PERF-10 | Open. Eval's short cache retains insertion order. The value of LRU promotion depends on hit distribution and observer state. |
| A-PERF-11 | Partial. Pretty output reserves the source length. Syntax verification still constructs an AST, including the unchanged-source case. |
| B-PERF-01 | Fixed fallback key through PAT-21. |
| B-PERF-02 | Partial. Simple missing required literals short-circuit. General extglob substitution still has expensive ambiguous boundary searches that are independent of repetition memoization. |
| B-PERF-03 | Open. Single-character replacement has a class path, and general case conversion invokes a compiled filter per character. The class masks and locale choices differ. |
| B-PERF-04 | Open. Static POSIX regex still consults a shared small cache per evaluation; flags and locale are part of the key. |
| B-PERF-05 | Open. Owned array expansion can copy all values before scalar joining. Pending shadowing and element cardinality must remain observable. |
| B-PERF-06 | Implemented. A fully escaped literal trim with no active pattern matcher decodes the literal once and performs a direct prefix/suffix comparison. The ordinary pattern grammar still handles active wildcards. |
| B-PERF-07 | Open. General bracket matchers can enter the thread locale each call. Default ASCII range ordering and named classes have different locale dependencies. |
| B-PERF-08 | Open. Case-insensitive substitution uses repeated folded-prefix checks. ASCII filtering must still honor Turkic case mapping where enabled. |
| B-PERF-09 | Retain live account lookup. Caching named home directories across commands needs a freshness contract for a mutable operating-system account service. |
| B-PERF-10 | Open micro-optimizations. The character class, quoting and brace helpers perform independent scans. No measured whole-command improvement is claimed. |

## Input and cross references

EDIT-02/03/04/05 correspond to PARSE-05/04/06/07. EDIT-10 now starts a sourced file from its live file position and commits successful fast reads. EDIT-11 corresponds to PARSE-18, EDIT-12 to PARSE-14, EDIT-28 to PARSE-24, and EDIT-34 to PARSE-42. XREF-06 remains a shared-offset synchronization cost before commands with observable stdin. XREF-11 is improved by the borrowed variable-bound ASCII slice. XREF-14 and XREF-15 refer to WORD-01–03. XREF-24/25 run a 600-arm pipe and a sourced definition over 128 KiB in the default runner. Each validates its final output under a process timeout. The optional benchmark also measures both inputs.

VAR-22 checks the relative index diagnostic and builtin status. VAR-26 checks the expression-local error and Bash recovery for arithmetic commands, numeric double brackets and let across all three input modes. GNU -c exits, while a named file or pipe discards the failing input line and can run the next line.

## Native verification

Run `python3 tests/review_r3_language.py /path/to/release/tonari /path/to/bash-5.3 --bench --baseline /path/to/ee9287c/tonari`. The driver uses private HOME/cwd, fixed locale, process timeouts and interleaves three repetitions. It verifies output before accepting timings. Runtime and session changes were developing in the same checkout. Timings are representative observations rather than a cross-platform baseline.

| Script workload, milliseconds, median of three | ee9287c release | New release | Bash 5.3.20 |
|---|---:|---:|---:|
| 600-arm case, pipe | 72.04 | 8.45 | 16.45 |
| 350 nested if blocks, pipe | 103.28 | 14.66 | 18.75 |
| 900 nested if blocks in an aliased source file over 128 KiB | 257.36 | 15.79 | 22.66 |
| 12 nested extglob matches | 18.36 | 6.24 | 11.47 |
| 12,000 variable-bound ASCII slices | 27.12 | 14.20 | 1838.76 |

The pipe still uses a one-byte reader. On this machine the two compound-input measurements take 51% and 78% of Bash time respectively. The large sourced definition takes 70%. Both latter cases miss the two-thirds target in this sample.
