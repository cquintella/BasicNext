# HOST.Exec

The contract of `HOST.Exec` in Basic Next 0.7. Every rule of the capability is
here; [0.7.md](0.7.md#hostexec-051) and [host.md](host.md) only summarize it. `bni`
and `bnc` implement it with the same observables.

`Run(program AS STRING, args AS STRING[]) AS Exec.Result OR Error` starts an
operating-system executable, without a shell, and waits for it. The program goes
on afterwards: this is not POSIX `execve`, and it does not interpret `.bn`
source. The capability is reached with or without `IMPORT`.

## The child

- `program` is an explicit path, or a name that the platform finds on `PATH`.
- `args` is a `STRING` vector of any length. The child receives `program` and
  then `args`, each one as it is: nothing splits them into words.
- The child starts in the working directory of the program and inherits its
  environment. It inherits no open file or connection.
- Its standard input is at the end (EOF). Its standard output and standard error
  are captured at the same time, each one apart, as UTF-8.

## The result

`Exec.Result` (canonical name `HOST.Exec.Result`) is an ordinary counted value,
without `Close`, with three fields that do not change:

| Field | Type | Value |
| --- | --- | --- |
| `ReturnCode` | `INT64` | The exit status. On POSIX, a child ended by a signal gives `-signal`; on Windows, the native status, not truncated |
| `Stdout` | `STRING` | What the child wrote to its standard output |
| `Stderr` | `STRING` | What the child wrote to its standard error |

A status other than zero is a result, not an `Error`: the caller reads
`ReturnCode`. `Error` is for a host that cannot start the child, wait for it or
capture what it writes.

## Errors

`Error.Code` is one of these constants, which are integer members of the
capability (`Exec.TIMEOUT`). An operating-system code may be in the text, never
in `Code`.

| Constant | Value | Meaning |
| --- | ---: | --- |
| `Exec.INVALID_ARGUMENT` | 1 | Empty program, embedded NUL, or invalid argument shape |
| `Exec.PROGRAM_NOT_FOUND` | 2 | Executable could not be resolved |
| `Exec.PERMISSION_DENIED` | 3 | OS permission prevented launch |
| `Exec.SPAWN_FAILED` | 4 | Other child-creation failure |
| `Exec.WAIT_FAILED` | 5 | Host could not observe termination |
| `Exec.CAPTURE_FAILED` | 6 | Pipe/read/capture failure |
| `Exec.INVALID_UTF8` | 7 | A captured stream is not valid UTF-8 |
| `Exec.CAPTURE_LIMIT` | 8 | stdout or stderr ceiling exceeded |
| `Exec.TIMEOUT` | 9 | Wall-clock ceiling exceeded |
| `Exec.TERMINATION_FAILED` | 10 | Required containment cleanup failed |
| `Exec.POLICY_DENIED` | 11 | Provider exists but execution policy denies the call |

## Limits

With `bni` and with `bnc` alike, a call has 60 seconds, from just before the start
until the child ended and its streams closed, and captures at most 16 MiB of each
stream. Past a limit the process tree is ended and the call returns `Error`, never
a result cut short. The configuration may lower the two limits, not raise them
([Execution policy](0.7.md#execution-policy)). At most 256 calls run at once on
POSIX; one more returns `Exec.SPAWN_FAILED`.

## Policy

- A target without an implementation refuses the program with
  `TARGET_UNSUPPORTED_HOST`.
- A host that cannot provide the capability fails before `Start` with
  `HOST_CAPABILITY_UNAVAILABLE`.
- A policy that denies the call makes it return `Exec.POLICY_DENIED`, and no child
  starts. The policy is read before the start. A restricted profile, as the kernel
  of a notebook, denies `HOST.Exec` by default.

Under `--sandbox`, `Run` starts only a program whose real path, with links
resolved, is in the directory of the running program (the `.bn` file, or the
executable) or below it (BDFL decision, 2027-01-02). The name is not searched on
`PATH`, and any other program is `Exec.POLICY_DENIED`. A program with no file
(`bni eval`, a session) starts none. The path is resolved just before the start, so
a program that renames links meanwhile may still reach another directory:
`--sandbox` guards against mistakes, not against hostile code.

## The process tree

The tree of a call is the child and every process it started that is still in the
child's process group (POSIX) or job object (Windows); the child leads that group,
or is assigned to that job, at the start of the call. A process that left the
group or job on purpose (`setsid`, a job breakaway) is outside the tree, and so is,
on POSIX, a child that another Basic Next program runs with `HOST.Exec`, which
leads a group of its own.

- **Timeout.** It ends the tree. On POSIX the whole group is signalled at once;
  when the system refuses that signal (macOS refuses it while the group's only
  member is the child that already exited), each member is signalled on its own,
  the deepest descendants first and the child last (BDFL decision, 2026-12-05). A
  member already gone is not a failure, so a timeout after the child exited is
  still `Exec.TIMEOUT`; a member still running that refuses the signal is
  `Exec.TERMINATION_FAILED`. Once the tree is ended, the call waits at most 2
  seconds for the streams of the child to close; a process outside the tree that
  still holds them does not keep the call past that.
- **The end of the call.** When the child ends by itself, a process still running
  in the tree is left alone.
- **The end of the program.** The end of `Start`, a `STOP` and an error also end the
  tree of every call still running (BDFL decision, 2026-12-31): on POSIX, a child
  being started at that moment included; on Windows, that child may be left, and not
  run. On Windows any other end of the process does it too, Ctrl-C and a forced end
  included; on POSIX a forced end (`SIGKILL`) or an abort leaves the children running.
- **A signal that ends the program.** `SIGINT`, `SIGTERM`, `SIGHUP` and `SIGQUIT`, on
  POSIX, with their default action, also end the tree of every call still running. A
  handler that the host of the program installed for them is kept; the one of
  `HOST.Keyboard` restores the terminal and ends the trees, whichever was used first.
- **A session and the debugger.** The program of a session (`bnr`) is the session: a
  call in a task goes on from one turn to the next, Ctrl-C ends every call running,
  and the end of the session ends what is left. Under `bni dap`, what a program left
  running ends when the debugger process does.

## In a task

`Run` waits, so a program that has something else to do calls it in a task:

```basic
IMPORT HOST.Exec AS Exec

FUNCTION Compress(path AS STRING) AS INTEGER OR Error
    LET args AS STRING[1]
    args[0] = path
    LET result AS Exec.Result OR Error = Exec.Run("gzip", args)
    IF result IS Error THEN
        RETURN result
    END IF
    RETURN result.ReturnCode AS INTEGER
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET task AS Task OR Error = ASYNC(Compress, "report.txt")
    IF task IS Error THEN
        RETURN task
    END IF
    LET status AS INTEGER OR Error = AWAIT(task, 1000)
    PRINT status IS Error
END FUNCTION
```

What goes into a task and comes out of it follows the rules of
[`ASYNC`](0.7.md#async-submit-with-arguments): neither the vector of arguments nor
`Exec.Result` does, so the task makes the vector and returns the status or a text.

An `AWAIT` that runs past its timeout does not end the child. The task goes on,
and a later `AWAIT` gets its result; the limit of the call, or the end of the program,
ends the child.
