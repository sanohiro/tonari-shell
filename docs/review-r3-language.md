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
| R3-PARSE-10 | Fixed for ordinary substitutions, backquotes, and braced captures. Non-POSIX reads retain the original spelling and physical line, cache the executable AST by alias table identity and read options, and reparse when either changes. A Rust unit checks tree reuse and invalidation on redefinition. POSIX and substitutions inside a masked alias retain their read-time AST. The guard conservatively retains the read-time tree for any body whose source contains consecutive less-than signs. This protects a here-document collected from outside the substitution and also covers literal occurrences of the same spelling. |
| R3-PARSE-11 | Fixed. The last pending document in a command substitution can end on a physical delimiter immediately followed by its closing parenthesis. The parser retains the actual closer and reports a warning. Normal lines containing a delimiter prefix remain body text. |
| R3-PARSE-12 | Fixed. Ordinary alias edits map token positions back to source offsets. Joined replacements retain one location marker for each original physical newline, including when the replacement inserts additional command lines. |
| R3-PARSE-13 | Retain physical-stack protection. Function and eval recursion use the runtime stack; a fixed count from Bash is not a portable capacity. See runtime review. |
| R3-PARSE-14 | Improved. The stream reader retains a nested unfinished and/or list or conditional operand across physical lines. It checks each independently complete body fragment, including ordinary escaped-newline unary tests. The full grammar verifies the closing command. |
| R3-PARSE-15 | Improved. Short alias chains inspect the frame vector. Longer chains maintain an active-name hash set for cycle checks. A separate masked-table copy is used only for nested parser entry. |
| R3-PARSE-16 | Improved. A literal hash embedded in a word can follow the ordinary replacement path. Actual token-start comments, a partial lexical word, and trailing operators which can absorb the following bytes retain suffix relexing. |
| R3-PARSE-17 | Fixed for a brace-tilde move operand. The source trailing move marker is removed before the ordinary redirect diagnostic. |
| R3-PARSE-18 | Fixed terminal status. A malformed multiline compound stops with 2. Bash executes a detached line before failing at fi. Tonari discards the invalid compound atomically. The old regression now checks the resulting status and empty output. |
| R3-PARSE-19 | Fixed. The prompt reader converts a prompt-level pair of backslashes into shell input and records the byte positions of other decoded escapes. Nested dollar substitutions and backquotes retain those literal pieces through their own quoting rules. Four default comparisons cover one literal slash, the working directory and an escaped dollar. |
| R3-PARSE-20 | Fixed. A braced command substitution can end immediately after a completed compound. The grammar confirms the preceding list before accepting this boundary. |
| R3-PARSE-21 | Retain original physical line tracking. GNU command substitution applies context-specific adjustments. Same-command cases should be compared independently before adding any line offset. |
| R3-PARSE-22 | Fixed for compact brace groups. The pretty-printer preserves the original physical line containing a brace group, after verifying its grammar. This keeps an embedded if/fi together. The regression checks the original declaration and reruns the formatted function. |
| R3-PARSE-23 | Fixed. History designator words use space, tab and newline as delimiters. Nonbreaking and ideographic spaces remain part of the original word. |
| R3-PARSE-24 | Improved. Ordinary grammar errors carry their parser line and a bounded spelling of the pending token. String, script, source and stdin diagnostics include it. Lexer-only and incomplete productions can still report their opening unit. |
| R3-PARSE-25 | Retain source spelling of BASH_COMMAND. Locations can refer to original source slices. GNU normalizes ANSI-C quoted words in some diagnostics. |
| R3-PARSE-26 | Fixed. At the end of an interactive line, the reader checks a pending here-document header for a grammar error before asking for body data. The parser unit distinguishes an invalid header from a valid header awaiting its delimiter. |
| R3-PARSE-27 | Split by GNU grammar. An unadorned conditional word followed by newline is a syntax error. A complete binary or unary test can be followed by newline and a Boolean operator. The driver checks both forms. |
| R3-PARSE-28 | Fixed. A completed early-closer here-document emits the warning after successful collection. The adjacent-delimiter form also reports the expected physical terminator. |
| R3-PARSE-29 | Retain original function text where available. The supported declaration contract includes reparsing with the same behavior. Formatting is source-preserving. |
| R3-PARSE-30 | Fixed. Prefix position after time or negation recognizes indexed assignments. A preceding command word keeps the same spelling an argument. |
| R3-PARSE-31 | Fixed by runtime redirect handling. With both a literal invalid descriptor and an ambiguous expansion, Bash and Tonari identify the descriptor variable and report an ambiguous redirect. |
| R3-PARSE-32 | Retain finite grammar and arithmetic guards. The grammar and arithmetic AST still have distinct stack costs. |
| R3-PARSE-33 | Improved. The masked-alias cache holds four entries under one weak original-table identity and also checks active frames. Alternating two substitutions now reuses both masks. The default live-context tests exercise redefinition and the optional benchmark alternates both names. |
| R3-PARSE-34 | Improved. A proven command-position brace, or a brace introduced by a recognized function header, carries its delimiter state forward. Ambiguous closers consult the grammar once at that position. Here-document and case grammar retain the fallback. |
| R3-PARSE-35 | Improved. A nested prompt render evaluates dynamic time and directory escapes once and records their literal spans. Recognizing an unhandled escape can still inspect its short spelling twice. Four GNU comparisons cover the resulting quoting. |
| R3-PARSE-36 | Partial. Alias rewriting now retains physical source mapping and registers existing document body ranges for the joined scan. Other nested lexer context still uses scoped source-address tables. |
| R3-PARSE-37 | Retain separate syntactic callers until quote, assignment, and named-home handling can share differential tests. The suffix scanner and account resolver have different responsibilities. |
| R3-PARSE-38 | Refactored. OperandMode names the ordinary, substitution-pattern and alternative-word grammar. Only the substitution pattern can use an initial literal slash. Nested quoting and assignment context remain explicit in the alternative variant. |
| R3-PARSE-39 | Retain layered fast paths. The file reader can update an existing scalar directly. The general parser still has to produce a proper AST. |
| R3-PARSE-40 | Retain separate outputs. Pretty output must parse again, while history preserves comment/recall behavior. Both newline-handling paths have dedicated fixes. |
| R3-PARSE-41 | Fixed. The indexed-word conversion returns an error if a saved prefix length cannot remove an actual subscript. Both call sites propagate that error through ordinary command preparation. |
| R3-PARSE-42 | Partial architecture. Streaming input retains independent fragments and here-document continuation state. The ordinary parser verifies complete physical units. This is not a retained AST/token parser for every unfinished production. |

## Expansion and arithmetic

| ID | Disposition and evidence |
|---|---|
| R3-WORD-01 | Fixed special parameters and builtin recovery. Stored data can read status, process identities, flags and positional parameters. An unsupported stored command operation still receives the documented data-only diagnostic. The unset builtin can return failure without discarding the rest of the input unit for that rejection. |
| R3-WORD-02 | Fixed numeric-reference reads. Stored-index evaluation carries the arithmetic failure into the expansion error together with the expression text. |
| R3-WORD-03 | Fixed ordinary nameref reads. Out-of-range target reads warn and produce an absent value. Nounset then applies to the read. Cyclic names use the session warning path. |
| R3-WORD-04 | Fixed for plain, indexed and all-element operands. A missing subject suppresses modifier operands, including arithmetic slice bounds. The indexed-element value is captured once before resolving the pattern. The driver checks an inactive bound, inactive replacement and a single increment on a present element. |
| R3-WORD-05 | Fixed for the native 28-cell parameter matrix. Modified quoted @ fields retain separate argv elements and use the current IFS when assigned to a scalar. Unquoted trim and @Q use IFS, while unquoted replacement, case conversion and slicing join with spaces. The default operand keeps the ordinary @ scalar join. |
| R3-WORD-06 | Fixed. Arithmetic reads of absent entries in an initialized array produce zero under nounset. Missing arrays still use the unbound-variable diagnostic. |
| R3-WORD-07 | Fixed numeric index provenance. Previously expanded arithmetic treats a remaining dollar expression in a numeric index as invalid. Recursively read variable text and stored names retain their data-only evaluator. |
| R3-WORD-08 | Fixed for direct unset and command unset. The reader marks a source array reference, and pre-dispatch word expansion retains the marker for a single result. Unset treats the associative key as data and sends an already expanded numeric expression straight to arithmetic. Stored operands retain their separate data-only evaluator. GNU execute_cmd.c fix_arrayref_words and builtins/common.c builtin_arrayref_flags describe these different input paths. |
| R3-WORD-09 | Improved. An absent required unquoted top-level literal rules out a match before entering the non-ASCII native-boundary fallback. Folded expressions and complex groups still have separate paths. |
| R3-WORD-10 | Fixed. The decimal scalar fast path for underscore consults the last command argument. Other arithmetic reads already use the dynamic scalar path. |
| R3-WORD-11 | Improved. Numeric nameref errors retain the index expression, arithmetic diagnostics identify the recursively evaluated variable value, and readonly/unbound diagnostics omit the arithmetic command prefix. Empty and all-element numeric reads identify the full array target. GNU also emits a trailing error-token snippet for several malformed arithmetic operators; Tonari retains its shorter diagnostic. |
| R3-WORD-12 | Fixed. Indirect numeric targets preserve the actual typed evaluation error. A normalized negative result uses ordinary relative-index resolution and produces the absent-value/default behavior. Canonical decimal checks also preserve octal semantics. |
| R3-WORD-13 | Fixed for the three report inputs. A failed := through an empty key or a relative nameref index discards the physical command line. An empty subscript arithmetic read warns and yields zero. The driver compares all three modes. |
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
| R3-WORD-24 | Retain indexed-decimal shortcut. The 2,000/4,000/8,000 conditional arithmetic control remained below one third of GNU time at the largest size. The general Variables::get path also sees temporary and indirect bindings. A direct Session::element read there would bypass those semantics. Caching Binary alone cannot eliminate those lookups. |
| R3-WORD-25 | Defer restructuring nested braces. The 8/16/32-depth, 200-expansion control showed real growth and missed the two-thirds target at depth 32. Siblings::next copies surviving parts and choice scans the next alternative. Removing those traversals requires an indexed part-span representation or a specialized literal-only emitter. Reusing complete generated strings would increase live storage and does not by itself eliminate rescanning. |
| R3-WORD-26 | Partial. The underscore lookup and arithmetic whitespace recognition are corrected in specialized paths. General evaluation, repeated plans and scalar fast paths still coexist. |
| R3-WORD-27 | Retain the data-only operation set. Sharing a normal expansion evaluator would need an explicit capability contract for stored names. Some modifier implementations still duplicate work. |
| R3-WORD-28 | Partial. The temporary IFS join rule is corrected. Name recognition and immutable word joining still have separate callers. |
| R3-WORD-29 | Partial. Numeric arithmetic now distinguishes already-expanded input from stored subscript spelling. Associative quoting paths still encode different context rules. |
| R3-WORD-30 | Partial. Nounset length handling was corrected on initialized indexed targets and uninitialized arrays. Stored arithmetic parameter lengths and ordinary word lengths retain different entry points. |
| R3-WORD-31 | Typed scalar-write handling now attributes a readonly nameref failure to its ultimate variable. The 3-case status/value check covers a scalar, indexed element and nameref. The shared session constant remains at the boundary for string-returning session mutations. Migrating the entire session error API is separate from the observed diagnostic, and an error-only change has no meaningful throughput control. |

## Pattern matching and conditional expressions

| ID | Disposition and evidence |
|---|---|
| R3-PAT-01 | Improved. Nested repetitions reuse the endpoints for each branch and input offset within a match. The cache has a fixed total budget. The bounded benchmark measures matching through a real conditional. |
| R3-PAT-02 | Fixed. Literal parentheses inside an extglob alternative balance before the alternative separator or outer close. Both the literal-parenthesized branch and a following alternative match GNU. |
| R3-PAT-03 | Fixed. has_group skips escaped bytes. Generated literal operator text does not enter pathname expansion merely because it precedes an opening parenthesis. |
| R3-PAT-04 | Mitigated. Before native regcomp and before running a cached regexec the shell checks physical headroom against a reserve proportional to ERE groups and branching/repetition operators. Escaped and bracketed symbols do not count. The reserve is a conservative estimate; libc has no portable internal stack-usage API. |
| R3-PAT-05 | Improved. Scanning an incomplete POSIX bracket-list member stops at the next list delimiter. Either bracket can itself be the single-character collating or equivalence operand. This preserves the portable ERE fallback on musl while avoiding a suffix scan for every incomplete opener. |
| R3-PAT-06 | Improved. Homogeneous @, + and * wrappers around an unambiguous complete expression are reduced to one wrapper before recursive compilation. Other group grammars retain the nesting and physical stack guards and can fall back to literal matching. |
| R3-PAT-07 | Fixed. GNU Bash 5.3 glob matching accepts a closing bracket as a collating element and treats its equivalence spelling as ordinary list syntax. The ERE operator matches the bracket in both spellings, including in POSIX mode. The punctuation probe agreed on all six ERE rows with Darwin Bash 5.3.20 and Linux glibc Bash 5.3.9 and 5.2.37. |
| R3-PAT-08 | Fixed using the native equivalence class in addition to exact matching, as in the GNU smatch.c fnmatch fallback. Darwin en_US.UTF-8 matches a/A/à/á in the a class. Static Linux musl and glibc expose different en_US tables; both match only a among these inputs in C. |
| R3-PAT-09 | Fixed. A trailing backslash in the final active pathname component is quoted as a literal before native matching. A terminal active star followed by a backslash retains GNU nonmatching behavior. The fixture covers a directory and file ending in a backslash. |
| R3-PAT-10 | Retain native enumeration for explicit unsorted order. Bash can build its list in reverse readdir order. Normal Linux pathname sorting remains byte ordered. |
| R3-PAT-11 | Fixed. Parameter ranges refresh the effective collation at use, and pathname expansion scopes its active range handle to the effective locale. Tests compare an inline assignment against a preceding assignment under the same libc. |
| R3-PAT-12 | Retain declared UTF-8 shell text model. Byte, code-point, OS-regex and path handling can differ in C locale. Normal filename ordering has a separate platform contract. |
| R3-PAT-13 | Retain the documented UTF-8 shell-string contract. An OS regex can report a C-locale capture ending inside a multibyte scalar. Such a split cannot be returned as a shell string. See the compatibility guide’s encoding observations. |
| R3-PAT-14 | Retain the reachable-end interpretation for nullable groups. GNU gives context-dependent answers for some combinations of empty alternatives and wildcards. |
| R3-PAT-15 | Retain literal fallback for a malformed group. An unclosed extglob should not silently match an arbitrary remainder. |
| R3-PAT-16 | Retain reparsing GLOBIGNORE under current options on assignment. This follows the active setting and also avoids stale behavior on reassignment. |
| R3-PAT-17 | Retain the stored-data subscript contract. Test-variable operands use data-only evaluation. A command substitution provided in the string is outside that contract. |
| R3-PAT-18 | Improved. The bulk matcher admits a single-character collating symbol or equivalence member and documented portable one-character symbol names. Multi-character native elements retain the original matcher. Locale-sensitive brackets bypass the persistent per-character cache. |
| R3-PAT-19 | Improved for the reported missing trailing group. A required + or @ group checks the right edge of each alternative before allocating match rows or trying all starting positions. Other ambiguous general suffixes can still require testing individual boundaries. |
| R3-PAT-20 | Improved. The regex builder keeps the byte position at which an unquoted bracket or trailing escape can affect the following quoted piece. Each ordinary quoted piece advances this position. An unfinished bracket still uses the POSIX bracket grammar. |
| R3-PAT-21 | Fixed in resolve_names. The cache stores the requested locale names separately from the C-locale fallback handle. Repeated identical unavailable names now reuse the fallback. |
| R3-PAT-22 | Retain separate caches for different outputs. AST conditional matchers, global regex cache and pathname enumeration have different owners. Range-mode key consistency remains tied to PAT-11. |
| R3-PAT-23 | Partial. Real group recognition now handles escapes. Magic recognition for pathname, replacement, and bracket contexts still differs by design. |
| R3-PAT-24 | Retain session-local and sessionless matching entry points. Parameter and pathname callers now explicitly scope their range handle, and regex and case use their respective character locale. The report supplied no behavioral failure at the sessionless fallback. Native and C-locale regressions exercise the scoped operations. |
| R3-PAT-25 | Retain distinct ASCII paths. Byte range matching, case mapping and fixed-literal matching consume different representations. No common faster implementation was established. |

## Second opinion cross-check

These IDs name the Gemini report entries. Ordinary parser and expansion witnesses were run independently with private HOME and cwd. A claim of a measured speedup is limited to the workloads below. Other performance entries describe inspected opportunities. Registration in the ledger distinguishes measured changes from proposals.

| ID | Disposition and evidence |
|---|---|
| A-BUG-01 | Fixed. The arithmetic delimiter scanner traverses quoted/escaped material and nested substitutions. An associative key containing a closing parenthesis evaluates to 5 in both shells. |
| A-BUG-02 | Fixed. The shared-offset stdin shortcut trims shell blanks. A colon followed by CR identifies a different command and produces status 127 in both shells. |
| A-BUG-03 | Fixed for braced substitutions under PARSE-08/20. Grammar lookahead at brace boundaries handles function and compound prefixes. |
| A-BUG-04 | Reject proposed Bash behavior. GNU 5.3.20 expands the replacement tilde and removes the unquoted backslash from the replacement word in the reported double-quoted examples. |
| A-BUG-05 | Changed. Here-document backquotes follow the active shell mode. With a backslash before each double quote around ok, the default GNU shell outputs the quotes and POSIX mode removes them. Direct piped comparisons exercise both CLI modes. |
| A-BUG-06 | Fixed. Delimiter scanning preserves the spelling of a nested substitution with its internal whitespace and quotes. The unquoted body still expands. |
| A-BUG-07 | Fixed bracket-aware slice scanning, including colons/question marks and escaped quote characters inside array indices. GNU itself treats an unparenthesized colon in a bare associative key as a substring delimiter. Tonari also accepts that natural key spelling. |
| A-BUG-08 | Fixed. The continuation joiner includes replacement and case-modification operators. A split double slash performs global substitution in both shells. |
| A-BUG-09 | Fixed. Non-POSIX indirect argument-count expansion can have a default modifier and resolve to the final position. |
| A-BUG-10 | Fixed. A continued assignment name uses its logical length for the tilde prefix check. The result is the private HOME in both shells. |
| A-BUG-11 | Reject both suggested changes. GNU 5.3.20 prints POSIX timing for time with a double-dash argument, and rejects the empty timed command directly before a case arm separator. |
| A-BUG-12 | Fixed. Normal for/select accept brace bodies. A standalone semicolon after a newline-separated loop variable is a syntax error with status 2. |
| A-BUG-13 | Fixed. Nested substitutions in a one-command function wrapper use the outer source-line map. |
| A-BUG-14 | Split by shell mode. Bash 5.3.20 recognizes aliases opening case or parentheses at read time in POSIX mode. The POSIX scanner now recognizes a complete case header alias as well as a bare case keyword. A normal dollar substitution is delimited using its unexpanded grammar. Alias syntax errors during expansion set substitution status 2, leaving the enclosing echo able to print remaining text. |
| A-BUG-15 | Fixed. Tab-stripping here-document aliases with a trailing blank can expand the delimiter alias. |
| A-BUG-16 | Reject reported expected output. The final backslash on a final physical line is retained by actual Bash. The continued-newline case has different semantics. |
| A-BUG-17 | Fixed with WORD-01. The data evaluator shares status, PID and flag spelling with execute::parameter. |
| A-BUG-18 | Fixed. Repeated arithmetic comparisons trim exactly the whitespace consumed by the ordinary arithmetic scanner. |
| A-BUG-19 | Fixed. The function-body location is computed after reading its attached redirections. Compound-body grammar also rejects coproc and recognizes the select and conditional keyword constraints. |
| A-BUG-20 | Completion owner. The working revision produces both words for a simple brace list, matching GNU. Nonwhitespace IFS splitting has separate word-expansion coverage. |
| A-BUG-21 | Fixed. History word splitting preserves Unicode blanks, and history folding inspects the next non-newline word before inserting a semicolon ahead of in. |
| A-BUG-22 | Fixed command-number accounting for both file and text whole-group execution. History-enabled input keeps its physical-line path. An unknown history event inside a pending brace group drops that line alone in Bash 5.3.20 across file, pipe and command string. Both shells still execute the preceding and following commands. |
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
| B-BUG-12 | Reference correction. With a set variable, GNU Bash 5.3.20 returns 127 for the unsupported @Z transform in a command string and 1 in a file or pipe. Both shells accept the transform on an unset variable and preserve field cardinality. |
| B-BUG-13 | Reject generalized empty-subject replacement rule. Actual Bash leaves the reported empty prefix match unchanged, just as Tonari does. Suffix replacement and literal-star patterns have separate behavior. |
| B-BUG-14 | Fixed. A modified star expansion captures its join separator while resolving the word. A later arithmetic assignment to IFS cannot change the earlier result. |
| B-BUG-15 | Fixed. Compiled bracket expressions retain their own terminal-backslash handling before the native fallback. |
| B-BUG-16 | Fixed. The nested wrapper shortcut excludes a bracket opener. The ordinary fallback compares the malformed expression literally as GNU does. |
| B-BUG-17 | Reference correction. GNU pathexp.c recognizes nosort and calls stat without an lstat fallback in globsort_buildarray. A missing symlink target sorts before the one-byte and 100-byte files under size in both shells. The unsupported none spelling produces ordinary name order. |
| B-BUG-18 | Fixed the generated punctuation path. A generated underscore or hyphen now participates in adjacent parameter spelling. The leading-plus numerical example is a reference contradiction: GNU also prints unpadded decimal values. |
| B-BUG-19 | Fixed. The AST records whether a diagnostic operand was supplied, including an explicitly empty word. Only an omitted operand uses the default text. |
| B-BUG-20 | Fixed with PAT-11. Inline and separate locale assignments agree on each runtime. The named locale tables are host dependent. |
| B-BUG-21 | Fixed. Reading a nameref to the elements of a scalar or PIPESTATUS uses the same count as the corresponding direct reference. A temporary exported scalar has one index, its temporary value and the export attribute during assignment expansion. The driver checks lengths 1/2 and subsequent exported modifier values. |
| B-BUG-22 | Split finding. GLOBIGNORE now starts nesting at an extglob operator. POSIX tilde expansion avoids doubling a root slash. Direct POSIX HOME assignment was checked against the reference; cached GNU tilde-directory state can affect the expected spelling. |
| B-BUG-23 | Reject the blanket change. GNU 5.3.20 produces different traversal orders/sets for a leading recursive component and an explicit dot-slash recursive component in the ordinary symlink fixture, matching Tonari. |

| Performance ID | Result of implementation inspection |
|---|---|
| Y-PERF-01 | Partial. Streaming fragment validation avoids a full reparse for completed nested commands. The seekable lookahead still uses speculative boundaries and a deferred candidate. |
| Y-PERF-02 | Retain the ordered map after a native release prototype. Switching to a hash table and sorting only for listing changed complete-command medians by −0.01 to +0.21 ms across 800-alias workloads. See the controlled comparison below. |
| A-PERF-01 | Improved under PARSE-04–07. The large prefix now receives UTF-8 validation and a full parse at synchronization boundaries. Individual new lines are checked as they arrive. |
| A-PERF-02 | Partial. Shared Word parts reduce deep AST cloning. Statement/Location and buffered token sizes still affect memory traffic. The reports did not measure a representation change for those structs. |
| A-PERF-03 | Retain the non-seekable reader's ownership rule. Bulk reads may take data that the following builtin or external command must receive on fd 0. The shared-stdin regression checks the actual record. |
| A-PERF-04 | Retain verified speculative reads. Syntax-only scripts at 128/256/512 body blocks stayed below 5 ms in this M1 sample. Reader already reuses known newline offsets. A borrowed token slice cannot directly replace the mutable token queue during alias expansion, and parse_buffered combines two physical slices to retain one source for locations. Eliminating those copies requires a separate reader representation. The end-to-end control does not isolate allocations. |
| A-PERF-05 | Implemented. Plain UTF-8 runs copy across complete codepoint boundaries, including immediately next to expansions. Parser unit and end-to-end tests cover multibyte text. |
| A-PERF-06 | Improved with PARSE-15/16. Deep chain membership is indexed. Embedded word hashes no longer force suffix relexing. Nested alias masking retains a bounded cache. |
| A-PERF-07 | Retain indexed increment fallback. The control took 4.97/5.48/6.37 ms for 2,000/4,000/8,000 increments. Decimal element updates already use replace_indexed_decimal. An expanded immutable plan needs a typed lvalue and evaluation order to preserve index side effects, updates and inactive branches. Adding a unary opcode alone does not implement that workflow. |
| A-PERF-08 | Implemented for quoted, unstripped documents. The collector scans the original slice through its delimiter and copies the complete body once. Continuation, tab stripping and incomplete input retain their dedicated logic. |
| A-PERF-09 | Improved. The ANSI-C decoder copies literal UTF-8 runs up to a backslash in one operation. Quoted byte sequences still decode together. The specialized subscript scanner continues to identify quoting and expansions separately. |
| A-PERF-10 | Improved. A cache hit promotes the entry in the bounded 16-entry parsed-program store. A unit checks repeated access interleaved with 24 changing entries and verifies that a different source line still misses. The trap reader separately caches simple multiline actions. |
| A-PERF-11 | Partial. Pretty output reserves the source length. Syntax verification still constructs an AST, including the unchanged-source case. |
| B-PERF-01 | Fixed fallback key through PAT-21. |
| B-PERF-02 | Partial. Simple missing required literals short-circuit. General extglob substitution still has expensive ambiguous boundary searches that are independent of repetition memoization. |
| B-PERF-03 | Improved. A long single-class replacement or repeated case-filter operation caches results for ASCII characters in two bitsets scoped to that operation. Non-ASCII and Turkic folding continue to use the active locale. The cache applies only while the pattern and locale stay fixed. |
| B-PERF-04 | Retain shared locale- and flag-keyed compiled regexes. A repeated single expression hits the most recent cache entry in one comparison without rotation. Captures and BASH_REMATCH updates remain observable. A 4,000-match fixed-capture control took 6.38 ms versus GNU 27.36 ms. Rotating through 96 distinct expressions crossed the 64-entry capacity and increased elapsed time. Retain the bounded cache since each function can otherwise keep its own compiled expressions alive, including copies with the same source. Both locale and nocasematch affect the compiled result. |
| B-PERF-05 | Implemented the direct join for a single quoted array-value @ expansion in scalar context, before the ordinary word resolver materializes individual fields. Pending bindings, nounset, dynamic tables and words with additional content use the existing expansion path. A temporary scalar reached through a nameref now supplies one element to subsequent all-element reads and modifiers. |
| B-PERF-06 | Implemented. A fully escaped literal trim with no active pattern matcher decodes the literal once and performs a direct prefix/suffix comparison. The ordinary pattern grammar still handles active wildcards. |
| B-PERF-07 | Improved for repeated ASCII class checks in a single string operation with B-PERF-03. A scoped active locale and range handle also cover pathname iteration. An individual general bracket match can still enter its active locale. |
| B-PERF-08 | Improved. A case-insensitive suffix replacement walks backwards from the end of the subject. An ASCII first/all search uses two byte candidates for the initial character and verifies the whole folded needle at each candidate. Turkic and non-ASCII input use the locale-aware scalar search. |
| B-PERF-09 | Retain live account lookup. Caching named home directories across commands needs a freshness contract for a mutable operating-system account service. |
| B-PERF-10 | Improved the ANSI-quoting decision. Its control-byte scan now records high bytes, so plain printable ASCII skips a second classification pass. General class range endpoints and brace output still use their existing representations. |

## Input and cross references

EDIT-02/03/04/05 correspond to PARSE-05/04/06/07. EDIT-10 now starts a sourced file from its live file position and commits successful fast reads. EDIT-11 corresponds to PARSE-18, EDIT-12 to PARSE-14, EDIT-28 to PARSE-24, and EDIT-34 to PARSE-42. XREF-06 remains a shared-offset synchronization cost before commands with observable stdin. XREF-11 is improved by the borrowed variable-bound ASCII slice. XREF-14 and XREF-15 refer to WORD-01–03. XREF-24/25 run a 600-arm pipe and a sourced definition over 128 KiB in the default runner. Each validates its final output under a process timeout. The optional benchmark also measures both inputs.

VAR-22 checks the relative index diagnostic and builtin status. VAR-26 checks the expression-local error and Bash recovery for arithmetic commands, numeric double brackets and let across all three input modes. GNU -c exits, while a named file or pipe discards the failing input line and can run the next line.

## Native verification on Apple M1

Run `python3 tests/review_r3_language.py /path/to/release/tonari /path/to/bash-5.3 --bench --baseline /path/to/ee9287c/tonari`. The driver uses a private HOME and cwd, fixed locale and process timeouts. For these seven workloads it interleaves three repetitions. It verifies output before accepting timings. Runtime and session changes were developing in the same checkout. Timings are representative observations rather than a cross-platform baseline.

| Script workload, milliseconds, median of three | ee9287c release | New release | Bash 5.3.20 |
|---|---:|---:|---:|
| 600-arm case, pipe | 58.89 | 6.44 | 10.98 |
| 350 nested if blocks, pipe | 86.39 | 8.19 | 13.02 |
| 900 nested if blocks in an aliased source file over 128 KiB | 216.75 | 8.79 | 17.87 |
| 12 nested extglob matches | 15.84 | 4.81 | 8.71 |
| 12,000 variable-bound ASCII slices | 23.56 | 10.34 | 1624.40 |
| 360 continued conditional operands, pipe | 12.77 | 5.34 | 10.15 |
| Two alternating aliases with nested substitutions, 180 definitions | 10.16 | 5.10 | 9.55 |

The pipe uses a one-byte reader to preserve the next command’s access to fd 0. The case and nested-if pipes took 59% and 63% of Bash time. The large sourced definition took 49%. All seven workloads met the two-thirds target in this native run. A later integrated M1 release run met the target in six of these seven cases. The nested-if pipe took 11.59 ms against GNU 17.15 ms (67.6%). The case pipe took 8.35 ms against 13.71 ms. The compound-pipe measurements varied with machine load.

### Native Linux comparison

A native Xeon run of commit 8ccefc5 measured the case pipe at 3.02 ms against GNU’s 2.68 ms, the nested-if pipe at 4.55 ms against 4.03 ms, alternating aliases at 1.87 ms against approximately 1.90 ms, and the large source at 5.86 ms against 8.18 ms. These four cases missed the two-thirds target on this machine. A pipe still uses one-byte reads so a child can consume the next input byte. The parser also validates each fragment and builds the full AST at its closing boundary. The alias workload includes both process startup and initial declarations. These are retained costs; these timings do not apportion elapsed time among them.

### Pattern and decoder controls

A separate interleaved native run used one warmup and four timed fresh processes per shell. The bounded fixtures verified the resulting value after every invocation. For the shorter decoder and case-filter controls, startup represents much of the elapsed time.

| Workload, median milliseconds | ee9287c release | New release | GNU Bash 5.3.20 |
|---|---:|---:|---:|
| Trim a single collating element from a 1,040-character subject | 4.28 | 4.09 | 10.16 |
| Match an ERE containing 900 alternating quoted pieces | 6.13 | 4.57 | 9.31 |
| Decode 30 ANSI-C quoted 128-character runs with escapes | 3.85 | 3.79 | 8.47 |
| Apply a case filter six times to 16,800 ASCII characters | 4.62 | 4.43 | 14.85 |
| Replace a folded suffix 50 times on 15,003 ASCII characters | 8.10 | 3.92 | 13.55 |

### Bounded controls for the remaining proposals

Run `python3 tests/review_r3_language.py <tonari> <bash> --bench` to repeat the controls, including the 400-assignment array join and the 24/48/96-expression working set. Each cell is a median in milliseconds for a complete script invocation. The first number is Tonari, the second is GNU Bash 5.3.20. On Apple M1, the two executables ran with a private HOME and C locale, with one warmup followed by five interleaved timed repetitions. The Tonari executable's SHA-256 begins `ec9415137b41`. All ordinary fixtures verify the result or a final array count. The syntax-only fixture expects status zero and empty stdout. A separate invalid tail produced status 2 at physical line 131 in both shells. These whole-script timings include startup and do not identify a particular allocation as the cause.

| Finding and input size unit | N | 2N | 4N |
|---|---:|---:|---:|
| WORD-24, 2,000 conditional arithmetic iterations with indexed decimal reads | 4.95 / 13.12 | 5.79 / 16.89 | 7.12 / 24.40 |
| WORD-25, 8 nested brace alternatives, expanded 200 times | 4.81 / 10.82 | 4.82 / 12.28 | 13.43 / 17.25 |
| A-PERF-04, 128 if blocks in one function, named file with -n | 4.43 / 9.25 | 4.34 / 9.41 | 4.77 / 9.56 |
| A-PERF-07, 2,000 increments cycling through four array elements | 4.97 / 13.63 | 5.48 / 17.79 | 6.37 / 25.34 |
| B-PERF-04, 1,000 matches of a static two-capture ERE | 4.99 / 14.04 | 5.44 / 18.53 | 6.38 / 27.36 |
| B-PERF-05, 256 array elements joined by quoted @ in 40 assignments | 5.18 / 11.32 | 6.64 / 14.76 | 7.46 / 17.88 |

The indexed arithmetic sum used `(i&1) ? a[i%10] : 1` over elements 1 to 10. The brace fixture used a single nested right-hand alternative and checked that the resulting positional count equaled depth plus one. The regex repeatedly matched ab1 with `^(ab)([0-9])$` and checked both captured groups. The join fixture used numeric values and comma IFS, then checked both ends of the space-joined assignment.

A second B-PERF-04 control performed 1,920 matches and rotated through 24, 48 and 96 distinct static expressions, each with a capture. Tonari took 5.75, 5.91 and 13.79 ms. GNU took 20.31, 19.83 and 21.13 ms. The first two working sets fit the 64-entry bank. The 96-expression cycle forces recompilation on each return to an earlier expression.

For B-PERF-05, two builds of the same native snapshot differed only in the direct scalar join. At 256, 512 and 1,024 elements joined 400 times, the original took 6.90, 9.32 and 13.95 ms. The prototype took 4.99, 5.55 and 6.16 ms. GNU took 19.08, 28.62 and 49.73 ms. At 40 joins, the same pair took 5.09/4.97, 5.30/4.88 and 5.81/4.70 ms. The optimization applies to the scalar result of plain quoted array values with a space separator. Words with a prefix or modifier and field-producing contexts retain their own expansion rules. Twelve semantic controls checked dense, sparse, associative, scalar, indirect, dynamic, empty and temporarily shadowed inputs. They exposed one pre-existing difference when a named reference denoted a temporarily shadowed array. The corrected implementation agrees with GNU on that case.

The WORD-31 failure control checked status and preserved value. Both shells reported 1/1 for a readonly scalar and a readonly indexed array element, and 1/5 for a readonly scalar reached through a nameref. The initial Tonari diagnostic identified the reference. GNU and the corrected Tonari identify its target. The normal test driver includes this check.

### Alias table prototype

Separate native release builds of the same snapshot used an ordered map and a hash map. The hash variant sorted names only when printing. Each workload ran in a new process, with one warmup and twelve timed repetitions per shell, interleaved on arm64 macOS. The numbers include process startup.

| 800 distinct aliases, median milliseconds | Ordered map | Hash map | GNU Bash 5.3.20 |
|---|---:|---:|---:|
| Declare individually | 4.38 | 4.17 | 9.33 |
| Declare with one builtin | 3.90 | 3.88 | 8.40 |
| Invoke every alias three times | 5.88 | 5.69 | 12.19 |
| Print the sorted table twelve times | 4.84 | 4.85 | 21.73 |

The largest difference was 0.21 ms, about 5% of one workload. Tonari retains the ordered table and removes repeated full-table copying and scanning in the parser. These measurements are specific to the 800-entry workload and the native allocator.
