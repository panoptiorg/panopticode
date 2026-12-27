# Test programs with known answers

About 1,800 small Go test functions in 185 packages. Each one moves data from `api.Remote()` (data from outside)
to some `api.Log(...)` lines and keeps it away from others. They show what an analysis finds and what it reports by
mistake.

Separate sessions of a language model wrote the programs. No session saw the code of the analysis. The writers of the
sets a, b and c could run it, and their task was to find its errors. The writers of the other sets never ran it.

## Truth and pairs

The programs run. `api.Remote` returns a text that names the line of its call. `api.Log` prints which of these texts
are in its arguments (the message does not count). A **pair** is "this `api.Remote` line arrives at this `api.Log`
line". `truth.txt` has each real pair, one in a line:

    <file>:<line of api.Remote> <file>:<line of api.Log>

An analysis finds a real pair, or it shows a **false** pair: one that is not in `truth.txt`. A branch that never runs
counts as false. The programs are hard on purpose. Each one has log lines where a value almost arrives: another field of
the same object, another caller of the same helper, a masked value.

## Run

    scripts/exam.py --panopticode core/target/release/panopticode

This needs Go, `panopticode` and the frontend `pc-fe` (`--go-frontend PATH`). Each package is scanned as a program of its
own. The table gives the real pairs, the pairs found with strong routes and with all routes, and the false pairs of
both.

    scripts/exam.py clos r5                 one line for each of these packages
    scripts/exam.py --set w                 only the sets w1 to w4
    scripts/exam.py --show lost clos        each real pair that is not reported
    scripts/exam.py --show false-sure       each false pair of the strong routes (also: --show false)
    scripts/exam.py --write-truth           run all programs and write truth.txt again

## Sets

`sets.txt` says in which set each package was written. We repaired panopticode with the errors that these programs
showed. So its result on them is **better than on code that it has never seen**.

## Add a program

1. Write a function `func T<Name>()` in a package here, or a new folder. A new folder needs a line in `sets.txt`.
2. Use only the standard library, `api` and packages of the same folder. Give each test both sides: a value that
   arrives and a value that does not.
3. The result must be the same in each run: no random, no time, no input, no data race. A branch that does not run
   must be impossible for a reason that is visible in the code.
4. Run `scripts/exam.py --write-truth` and read the new lines of `truth.txt`.
