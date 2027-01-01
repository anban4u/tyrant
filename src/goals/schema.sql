-- Everything Tyrant remembers about goals. Times are in ms. Text in [] or {} is JSON.
-- What can be worked out from other columns has none of its own. Where one looks as if it could, the
-- comment says why not. What cannot be true together is refused by a CHECK. A change here needs a new
-- user_version and a step in `upgrade`.

-- GOALS AND TASKS

-- A goal, or a vision that goals lead to: the only ones without a vision are visions.
CREATE TABLE goals(
 id TEXT PRIMARY KEY,
 vision TEXT NOT NULL DEFAULT '',           -- the vision it leads to, or '' for a vision
 labels TEXT NOT NULL DEFAULT '[]',
 title TEXT NOT NULL,
 brief TEXT NOT NULL,
 cwd TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('suggested','active','paused','done')),
 created INTEGER NOT NULL,
 -- Who does it, and how.
 runners TEXT NOT NULL,                     -- [{agent, profile, model, machine}]
 max_agents INTEGER NOT NULL,
 write INTEGER NOT NULL,                    -- agents may edit files
 isolate INTEGER NOT NULL DEFAULT 0,        -- each task in its own worktree
 review INTEGER NOT NULL,                   -- another agent reads the work first
 "check" TEXT NOT NULL DEFAULT '',          -- a command that has to pass before work counts
 commands TEXT NOT NULL DEFAULT '[]',       -- what Claude Code may run without asking
 trust TEXT NOT NULL DEFAULT 'no' CHECK(trust IN ('no','asked','yes')),
                                            -- Claude Code follows the project's own settings. An agent
                                            -- that suggests a goal can only ask for that
 -- What it does without the human.
 mode TEXT NOT NULL DEFAULT 'ask' CHECK(mode IN ('ask','start','decide')), -- see `Mode`
 budget INTEGER NOT NULL DEFAULT 200,       -- tasks start by themselves only below this
 -- An agent suggested it.
 author TEXT NOT NULL DEFAULT '',           -- who
 theirs INTEGER NOT NULL DEFAULT 0,         -- it wrote the brief, which is quoted. Ends with an edit, unlike `author`
 -- Git.
 folder TEXT NOT NULL DEFAULT '',           -- `cwd` inside of its repository
 base TEXT NOT NULL DEFAULT '',             -- the human's branch when it was created
 base_commit TEXT NOT NULL DEFAULT '',      -- and its commit
 tip TEXT NOT NULL DEFAULT '',              -- the newest work that landed
 merged TEXT NOT NULL DEFAULT '',           -- the newest work that the human merged
 sweep INTEGER NOT NULL DEFAULT 0,          -- reasons to tidy its worktrees since that was last done
 discard INTEGER NOT NULL DEFAULT 0,        -- it is done, and work that did not land may go
 -- For the page.
 each_task TEXT NOT NULL DEFAULT '',        -- the instruction for every `item`
 seen_assumptions INTEGER NOT NULL DEFAULT 0, -- when the human last read them
 CHECK(vision!='' OR state!='suggested' AND NOT write), -- only the human has visions, and goals do the work
 CHECK(vision!=id),
 CHECK(trust!='asked' OR state='suggested'),
 CHECK(NOT discard OR state='done'),
 CHECK(NOT isolate OR base_commit!=''),
 CHECK(merged='' OR tip!=''));

-- When a goal is done, see `Watch`. None if the human says so.
CREATE TABLE watches(
 goal TEXT PRIMARY KEY,
 aims TEXT NOT NULL DEFAULT '[]',           -- [{text, command, taste, live}]
 minutes INTEGER NOT NULL,                  -- test again after so many. 0 tests until it is done
 task TEXT NOT NULL,                        -- without aims: what an agent does each time
 state TEXT NOT NULL DEFAULT '' CHECK(state IN ('','doubt','fails','stuck','ask','merge','holds')),
                                            -- '' is not tested yet, and doubt one failure, which may be chance
 results TEXT NOT NULL DEFAULT '[]',        -- [{aim, met, text}] of the last test
 text TEXT NOT NULL DEFAULT '',             -- why it is stuck
 at INTEGER NOT NULL DEFAULT 0,             -- the last test
 next INTEGER NOT NULL DEFAULT 0,           -- and when it is due again
 rounds INTEGER NOT NULL DEFAULT 0,         -- tasks in a row that did not help
 tested TEXT NOT NULL DEFAULT '',           -- the `tip` that passed, so that a merge ends the goal
 -- The answers of older tasks are about aims that have changed since. These two still count.
 last INTEGER NOT NULL DEFAULT 0,           -- the last task it started
 judge INTEGER NOT NULL DEFAULT 0,          -- the last one that judged
 seen INTEGER NOT NULL DEFAULT 0,           -- goals of a vision reached when it last looked for more
 CHECK(iif(aims='[]',task!='' AND minutes>0,task='')));

-- Goals an agent suggested for a vision and nobody wanted, so that none suggests them again.
CREATE TABLE discarded(vision TEXT NOT NULL,title TEXT NOT NULL);

CREATE TABLE tasks(
 goal TEXT NOT NULL,
 n INTEGER NOT NULL,
 kind TEXT NOT NULL CHECK(kind IN ('plan','work','review','judge','discover','improve')),
 title TEXT NOT NULL,
 brief TEXT NOT NULL,
 state TEXT NOT NULL,
 phase TEXT NOT NULL DEFAULT '',            -- more about some states, see `LAND`
 created INTEGER NOT NULL,
 updated INTEGER NOT NULL,                  -- when `state` last changed
 "after" TEXT NOT NULL DEFAULT '[]',        -- the tasks it waits for
 target INTEGER NOT NULL DEFAULT 0,         -- the task that a review is about
 who INTEGER NOT NULL DEFAULT 0,            -- the saved agent that does it
 item TEXT NOT NULL DEFAULT '',             -- what it is about, of many
 origin TEXT NOT NULL DEFAULT '' CHECK(origin IN ('','plan','work','each','watch')), -- '' for the human
 theirs INTEGER NOT NULL DEFAULT 0,         -- an agent wrote the brief, which is quoted. Any origin can have that
 -- The newest attempt. Earlier ones are in `outcomes`.
 runner TEXT NOT NULL DEFAULT '',           -- {agent, profile, model, machine}
 run TEXT NOT NULL DEFAULT '',              -- its directory: goal-n-start
 session TEXT NOT NULL DEFAULT '',          -- the agent's own ID of the conversation
 before TEXT NOT NULL DEFAULT '',           -- these of the attempt before, if this one never starts
 starts INTEGER NOT NULL DEFAULT 0,         -- also counts those that never started: no run has a name twice
 attempts INTEGER NOT NULL DEFAULT 0,       -- failures since the human last said try again
 took INTEGER NOT NULL DEFAULT 0,           -- seconds, and the model that answered: for its outcome,
 model TEXT NOT NULL DEFAULT '',            -- which is only known after a review or a merge
 -- What came of it.
 result TEXT NOT NULL DEFAULT '',
 feedback TEXT NOT NULL DEFAULT '',         -- what was wrong, for the next attempt
 question TEXT NOT NULL DEFAULT '',
 options TEXT NOT NULL DEFAULT '[]',
 answer TEXT NOT NULL DEFAULT '',
 repeats INTEGER NOT NULL DEFAULT 0,        -- how often it got an earlier answer again
 told INTEGER NOT NULL DEFAULT 0,           -- it was told once to decide by itself
 -- Git.
 apart INTEGER NOT NULL DEFAULT 0,          -- the attempt had a worktree. `isolate` may have changed since
 checked TEXT NOT NULL DEFAULT '',          -- the check it passed already, which then need not run again
 "commit" TEXT NOT NULL DEFAULT '',         -- the merge that landed it
 made TEXT NOT NULL DEFAULT '',             -- the newest commit that did not land, missed if it disappears
 kept INTEGER NOT NULL DEFAULT 0,           -- a worktree of it holds more than its branch
 denied TEXT NOT NULL DEFAULT '[]',         -- [{run, usual}] what its newest attempt was refused
 PRIMARY KEY(goal,n),
 -- Every state there is.
 CHECK(state IN ('proposed','todo','running','asking','done') AND phase=''
  OR state='asking' AND phase='yours'        -- the human took it over, in the copy of its last attempt
  OR state='checking' AND phase IN ('','land','accepted','unreviewed') -- '' is under review, and the others land:
                                            -- as good work, as the human said, or without a review
  OR state='failed' AND phase IN ('','unreviewed') -- only because nobody could review it
  OR state='cancelled' AND phase IN ('','gone')), -- nothing is left to tidy
 CHECK((kind='review')=(target>0)),
 CHECK((origin='each')=(item!='')),
 CHECK(state!='running' OR run!=''),
 CHECK("commit"='' OR state='done'));
CREATE INDEX tasks_goal ON tasks(goal,state,updated);
CREATE INDEX tasks_state ON tasks(state,updated);
CREATE INDEX tasks_session ON tasks(session,goal,n) WHERE session!='';

-- WHAT HAPPENED

-- The log, for the page. The last one says when a goal changed.
CREATE TABLE events(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 at INTEGER NOT NULL,
 goal TEXT NOT NULL,
 task INTEGER NOT NULL,                     -- 0 for the goal
 kind TEXT NOT NULL,
 text TEXT NOT NULL);
CREATE INDEX events_goal ON events(goal,id);
CREATE INDEX events_kind ON events(kind,at,goal);

-- What later agents of a goal get to read: notes, decisions and assumptions, all of each.
CREATE TABLE notes(goal TEXT NOT NULL,at INTEGER NOT NULL,task INTEGER NOT NULL,text TEXT NOT NULL);
CREATE INDEX notes_goal ON notes(goal);
CREATE INDEX notes_assumed ON notes(goal,at) WHERE text GLOB 'Assumption:*';

-- One row for each attempt that is over, in that order. Its task says what kind of work it was.
CREATE TABLE outcomes(
 run TEXT PRIMARY KEY,
 at INTEGER NOT NULL,
 goal TEXT NOT NULL,
 n INTEGER NOT NULL,
 agent TEXT NOT NULL,
 model TEXT NOT NULL,
 session TEXT NOT NULL DEFAULT '',
 result TEXT NOT NULL CHECK(result IN ('passed','rejected','check','conflict','failed','limited','asked','cancelled')),
 why TEXT NOT NULL DEFAULT '',              -- what a failed one was told
 seconds INTEGER NOT NULL);
CREATE INDEX outcomes_at ON outcomes(at);
CREATE INDEX outcomes_task ON outcomes(goal,n);

-- WHAT THE HUMAN SAID ONCE

-- Answers in one goal, by the question as `question_key` has it.
CREATE TABLE answers(goal TEXT NOT NULL,question TEXT NOT NULL,answer TEXT NOT NULL,PRIMARY KEY(goal,question));

-- Rules for every goal in a folder. One may be an answer.
CREATE TABLE rules(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 text TEXT NOT NULL,
 folder TEXT NOT NULL,                      -- '' for everywhere
 enabled INTEGER NOT NULL DEFAULT 1,
 created INTEGER NOT NULL,
 question TEXT NOT NULL DEFAULT '',         -- `question_key`, which has the options too
 asked TEXT NOT NULL DEFAULT '',            -- the question as it was asked
 answer TEXT NOT NULL DEFAULT '',
 goal TEXT NOT NULL DEFAULT '',             -- where that was
 n INTEGER NOT NULL DEFAULT 0);

-- THE LIBRARY

-- Agents to use again, see `Saved`.
CREATE TABLE saved(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL,
 good TEXT NOT NULL,                        -- what it is good for
 how TEXT NOT NULL,                         -- its instructions
 agent TEXT NOT NULL,
 model TEXT NOT NULL,
 write INTEGER NOT NULL,
 changed INTEGER NOT NULL,                  -- when it last became another, so its record starts there
 gone INTEGER NOT NULL DEFAULT 0);          -- removed, but tasks still name it

-- Earlier instructions, with their record.
CREATE TABLE versions(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 saved INTEGER NOT NULL,
 how TEXT NOT NULL,
 fresh INTEGER NOT NULL,                    -- tasks that nobody had failed before
 passed INTEGER NOT NULL);                  -- and how many of them passed

-- Better instructions that an agent was asked for by a task, whose result says why.
CREATE TABLE drafts(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 saved INTEGER NOT NULL,
 goal TEXT NOT NULL,
 n INTEGER NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('asked','made','over')),
 was TEXT NOT NULL,                         -- a draft is only good for the instructions it was made from
 how TEXT NOT NULL DEFAULT '',
 at INTEGER NOT NULL,                       -- when `state` last changed
 CHECK(state!='made' OR how!=''));

-- ACCOUNTS AND OTHER MACHINES

-- What is known about the limits of each sign-in.
CREATE TABLE accounts(
 machine TEXT NOT NULL DEFAULT '',          -- '' for this computer, here and elsewhere
 agent TEXT NOT NULL,
 profile TEXT NOT NULL,
 windows TEXT NOT NULL DEFAULT '[]',        -- [{name, left, reset}]
 at INTEGER NOT NULL DEFAULT 0,             -- when that was so
 hold INTEGER NOT NULL DEFAULT 0,           -- nothing starts before this
 reason TEXT NOT NULL DEFAULT '',
 absent INTEGER NOT NULL DEFAULT 0,         -- because the agent is not installed, and not for a limit
 PRIMARY KEY(machine,agent,profile),
 CHECK(hold>0 OR reason='' AND NOT absent));

CREATE TABLE machines(
 name TEXT PRIMARY KEY,
 slots INTEGER NOT NULL,
 enabled INTEGER NOT NULL DEFAULT 1,
 hello TEXT NOT NULL DEFAULT '{}');         -- what it last said about itself, see `Hello`

-- Runs on other machines that are not tidied up yet, see `Away`.
CREATE TABLE away(
 run TEXT PRIMARY KEY,
 goal TEXT NOT NULL,
 n INTEGER NOT NULL,
 machine TEXT NOT NULL,                     -- its task may be on another one by now,
 agent TEXT NOT NULL,                       -- or with another agent
 state TEXT NOT NULL CHECK(state IN ('new','sent','going','stop','over','kept')),
 spec TEXT NOT NULL);                       -- what to run there, until it does

-- Where a goal has a repository on another machine, to be removed with it.
CREATE TABLE homes(goal TEXT NOT NULL,machine TEXT NOT NULL,PRIMARY KEY(goal,machine));

-- PEOPLE AND SESSIONS

-- Who else may read a goal.
CREATE TABLE shares(
 goal TEXT NOT NULL,
 login TEXT NOT NULL,
 notes INTEGER NOT NULL,                    -- with its notes
 changes INTEGER NOT NULL,                  -- with its code
 seen INTEGER NOT NULL DEFAULT 0,           -- when they last did
 PRIMARY KEY(goal,login));

-- Interactive sessions that Tyrant started, to manage them again after a restart. See `Managed`.
CREATE TABLE managed(
 agent TEXT NOT NULL,
 native TEXT NOT NULL,                      -- the agent's own ID of the session
 profile TEXT NOT NULL,
 cwd TEXT NOT NULL,
 model TEXT NOT NULL,
 write INTEGER NOT NULL,
 updated INTEGER NOT NULL,
 state TEXT NOT NULL,
 error TEXT NOT NULL,
 PRIMARY KEY(agent,native));

PRAGMA user_version=6;
