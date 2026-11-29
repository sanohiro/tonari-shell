# Third-round language audit

The comparison starts at ee9287c. The native reference is GNU Bash 5.3.20(1)-release on arm64 macOS. The GNU 5.3 sources used for the grammar, data expansion, arithmetic and pattern interpretation are `parse.y` (including `read_token_word` and `gather_here_documents`), `subst.c` (`parameter_brace_expand`, `parameter_brace_substring` and `string_list_dollar_star`), `expr.c` (`expr_streval`), and `lib/glob/sm_loop.c` and `strmatch.c`. The local compatibility guide defines the data-only contract for stored indexed subscripts, the supported text encoding, and the platform collation contract. The native executable determines observable output when a report and the GNU implementation disagree.

“Fixed” identifies a changed path. “Partial” identifies the specific remaining case. “Open” records a source finding or compatibility gap without claiming a fix. “Retain” records a design or reference decision. Wide-input benchmarks use ordinary bounded scripts. Stack, input ownership, and data boundaries also receive static inspection.

## Parser and input

| ID | Disposition and evidence |
|---|---|
| R3-PARSE-01 | Fixed. The joined lexer receives the physical extents of previously consumed here-documents. Its newline handler skips those bytes before any new token. Extents follow subsequent alias replacements. |
| R3-PARSE-02 | Runtime change. Parsed Word parts share storage. Iterative release handles the last stored reference. See the runtime review for limits and tests. |
| R3-PARSE-03 | Fixed. Function rendering compares the last token in physical coordinates to the here-document extent. The declaration witness checks the body text appears once after another alias has expanded. |
| R3-PARSE-04 | Fixed for the measured case stream. The case reader returns the pending esac delimiter. Single and multiline arms validate independently while the input reader preserves fd 0 ownership. |
| R3-PARSE-05 | Fixed for the measured body lines. Independent command validation admits a closing spelling in an ordinary argument. Inner if and here-document fragments can complete without revisiting the outer prefix. |
| R3-PARSE-06 | Improved above 128 KiB. The fragment survives a reader refill. The benchmark sources a function with hundreds of inner conditionals above the old threshold. |
| R3-PARSE-07 | Improved with a live, unused alias. Only a line containing a potential alias spelling falls back to the full grammar. A regression also uses an alias as the real closing brace. |
| R3-PARSE-08 | Fixed. The braced substitution reader verifies a possible closing brace against the grammar when a group opener appeared in a function header. |
| R3-PARSE-09 | Fixed. Pretty-printing a background condition retains the background separator and produces rereadable syntax. |
| R3-PARSE-10 | Open. Normal command substitutions store an AST at read time. Bash can use definitions live at execution time. POSIX mode has its own frozen alias rules. Changing the representation must preserve physical line locations and deferred diagnostics. |
| R3-PARSE-11 | Open. An ordinary delimiter is a whole physical line in here_doc::body. Bash also accepts an adjacent substitution closer with a warning. |
| R3-PARSE-12 | Fixed for ordinary expanded aliases. Rewritten token positions map to original byte positions before computing the line number. Materialized joined replacements with embedded newlines remain a separate case. |
| R3-PARSE-13 | Retain physical-stack protection. Function and eval recursion use the runtime stack; a fixed count from Bash is not a portable capacity. See runtime review. |
| R3-PARSE-14 | Partial. Independently valid commands followed by another and/or operator can extend the same pending list. A conditional operand split across escaped newlines still relies on ordinary parsing. |
| R3-PARSE-15 | Open performance. alias_at checks active frame names linearly and nested alias masking copies an ordered table. The short alias-chain correctness fixture remains valid. |
| R3-PARSE-16 | Partial. The physical extent mapping makes suffix relexing correct. Joined replacements still relex the suffix when they can consume following syntax. |
| R3-PARSE-17 | Fixed for a brace-tilde move operand. The source trailing move marker is removed before the ordinary redirect diagnostic. |
| R3-PARSE-18 | Fixed terminal status. A malformed multiline compound stops with 2. Bash executes a detached line before failing at fi. Tonari discards the invalid compound atomically. The old regression now checks the resulting status and empty output. |
| R3-PARSE-19 | Open. The prompt escape table and the lexer of a nested backquote decode different layers of backslashes. Ordinary nested prompt escape coverage remains in the second-round suite. |
| R3-PARSE-20 | Fixed. A braced command substitution can end immediately after a completed compound. The grammar confirms the preceding list before accepting this boundary. |
| R3-PARSE-21 | Retain original physical line tracking. GNU command substitution applies context-specific adjustments. Same-command cases should be compared independently before adding any line offset. |
| R3-PARSE-22 | Open presentation difference. The formatter tracks then/do/else depth, while brace groups retain original layout. Formatting and rereadability are separate checks. |
| R3-PARSE-23 | Fixed. History designator words use space, tab and newline as delimiters. Nonbreaking and ideographic spaces remain part of the original word. |
| R3-PARSE-24 | Open diagnostics. Invalid syntax currently carries a short reason. Reporting the offending token and its physical line would require preserving the lexer/grammar error location through parse probes. |
| R3-PARSE-25 | Retain source spelling of BASH_COMMAND. Locations can refer to original source slices. GNU normalizes ANSI-C quoted words in some diagnostics. |
| R3-PARSE-26 | Open. The lexer collects pending documents before the reader reports invalid surrounding syntax. Interactive recovery needs a prompt-level input boundary witness. |
| R3-PARSE-27 | Partial reference difference. GNU accepts a newline before the closing double bracket. Operator positions on the next line differ. The ordinary continued and/or regression distinguishes these positions. |
| R3-PARSE-28 | Open. Early substitution closer collection does not emit every GNU warning. Ordinary end-of-input warnings use the delimiter from HereDocHint. |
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
| R3-WORD-05 | Open compatibility detail. Quoted element expansions can retain multiple fields, while scalar contexts join them. The simple scalar assignment case agrees with Bash for both forms under a nondefault IFS. Some modifier/context combinations still differ. |
| R3-WORD-06 | Fixed. Arithmetic reads of absent entries in an initialized array produce zero under nounset. Missing arrays still use the unbound-variable diagnostic. |
| R3-WORD-07 | Fixed numeric index provenance. Previously expanded arithmetic treats a remaining dollar expression in a numeric index as invalid. Recursively read variable text and stored names retain their data-only evaluator. |
| R3-WORD-08 | Open. Unset receives flattened argv. The remaining re-expansion difference needs per-argument provenance through preparation and builtin dispatch. Indexed stored command substitutions remain unsupported. |
| R3-WORD-09 | Open non-ASCII substitution performance. Width and bulk matching optimizations are restricted to particular pattern forms. The general matcher still examines multiple candidate boundaries. |
| R3-WORD-10 | Fixed. The decimal scalar fast path for underscore consults the last command argument. Other arithmetic reads already use the dynamic scalar path. |
| R3-WORD-11 | Partial. Numeric nameref errors retain the expression, and unbound array arithmetic names the base. Exact GNU error token and prefix text still vary by arithmetic context. |
| R3-WORD-12 | Open. Indirect target validation has its own invalid-name diagnostic, which still merges malformed names with some computed index failures. |
| R3-WORD-13 | Partial. Ordinary nameref reads and rejected stored builtin data now have distinct recovery. Direct substitution, assignment, and builtin arguments still have other recovery branches. |
| R3-WORD-14 | Fixed simple prefix shadows for a nameref to a scalar and element zero of a prefixed binding. The expansion looks up the pending binding before the session snapshot. |
| R3-WORD-15 | Fixed for undeclared and declared-but-uninitialized arrays. A genuine initialized empty array remains zero under nounset. |
| R3-WORD-16 | Fixed. The length of an absent indexed target reached through a nameref can be zero when the target array is initialized. |
| R3-WORD-17 | Fixed. Case conversion applies to lower/uppercase characters. A titlecase Unicode character survives a transformation. |
| R3-WORD-18 | Fixed. Positional star expansion gets its join separator from the bound shell IFS, including during temporary prefix construction. |
| R3-WORD-19 | Retain temporary assignment isolation. The existing expansion tests cover updates to a pending binding. A write to an unrelated variable already reaches the session. GNU also changes the outer variable when a temporary prefix shadows that same counter. |
| R3-WORD-20 | Partial. Stored status is available to the data evaluator and the ordinary printf target fixture produces the Bash element. Read/printf still use additional target-validation paths. |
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
