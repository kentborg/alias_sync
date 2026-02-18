# I Tried the Impossible, and Failed

I tried to create a non-trivial program that on its first run would be
both complete and correct. I failed, as far as I know there was one
runtime bug in version 1.0.0. (Yeah, yeah, there were also a couple install
bugs. Installation is hard!)

Version 1.0.4 seems to be running great.

It was my first attempt, I'll do better next time.


## The Program

I am one of those very rare individuals who runs his own e-mail
server. In my case I run two servers as a redundant pair, both are up
and live and running at the same time. Users can use one or the
other. (They sync mailboxes via a feature in Dovecot, the IMAP
server.)

Because I control my e-mail, I can have whatever e-mail addresses I
want in my domains, doing whatever I want them to do.

When I am lined up for the car rental counter it would be nice to have
an easy way to create a new e-mail alias for that specific car
rental company, before I get to the front of the line.

So this program lets me send a specially formatted e-mail to a special
e-mail address. It creates the alias asked for in the e-mail, and I
get back a confirmation e-mail demonstrating that the new alias works.

I first wrote this program years ago, it was easy. But at that point I
was running my e-mail on a single server. This new program is much
more complicated, to handle outages of one server or the other,
and always keep the two servers' alias files in sync.

The program is pretty complicated: It runs on two different servers,
communicating securely over mutual TLS, keeping alias data always in
sync, and works in cooperation with Postfix.

I did not write this new version (not one line of source code), Claude
Code did.

But I was crucial and worked hard on it, honest.


## The Stunt

A few days into the project things seemed to be going well enough that
I got a crazy idea: I wanted the program to be correct and complete
the very first time I ran it.

I failed, but arguably came pretty close.

Installation is *hard*, reality has so many poorly defined rough
edges. I didn't get it all working until version 1.0.4.

- Version 1.0.0 was packaged wrong, `dpkg` wasn't finding things in
  the `.deb` file.

- Version 1.0.1 was better, all the parts were found, but it was built
  against a version of libc that didn't match what was on the target
  machine.

- Version 1.0.2 didn't work because there are manual steps in the
  installation, and the human doing the install (that was me) messed
  up. There was also a design flaw in the installation that was good
  to fix, but had the human been capable of following directions
  there would have been one fewer version to get to working.

- Version 1.0.3 installed, and the first time I could run it…it
  failed. An authorization check was checking the wrong parameter.
  
- Version 1.0.4 worked!

Arguably, there were three installation bugs and only one program bug.


## The Process

This was possible because Claude Code is quite good (while still being
an occasional idiot). 

It was also possible because I squeezed Claude Code between two
anvils.

On one side was the human, me, being a kind of micromanager who would
drive any other human crazy.

On the other side was the Rust compiler, and the Rust "linter",
Clippy. They are very picky. If the compiler is happy there are large
categories of bugs which simply cannot exist in the program. Further,
if Clippy is happy there are lots of "that is a bad idea" that have
also been avoided.

Rust programmers come to expect that after they have written a dozen
or maybe a few dozen lines of code, and they do a run, the program
will work the first time. Because Rust is so picky. This goal here was
to have our 6,000 lines of code work first time.

In the end it was 7,500 lines of code, 5,400 lines of tests, and 4,700
lines of specifications, and it worked, after installing and fixing
one runtime bug.

I have heard a new buzz-phrase recently "shift left", it seems to be
the new "agile", from a random web page:

    moving tasks earlier (left) in the software development life cycle instead of waiting until later stages.
    
So important things move left, but that same web page doesn't list
what unimportant things move right. Everything is a priority??

No, everything cannot be a priority. If some things shift left, other
things must shift right. What are they?

In this case, coding. I didn't ask Claude to write any code until more
than halfway through the process. I spent a lot of time on specs, and
because Claude can read `.md` files pretty well, Claude helped on
organizing them in a way that would be efficient to implement, making
sure they are self-consistent, spotting holes, etc. Before I declared
1.0.0, I asked lots more questions, and a couple fatal bugs were found
at that point. But not the last one.


## Stylistic Battles

I have frequently had discussions with fellow programmers where they
ask "Why do you want to do that?", and then they tell me "You do not
want to do that.", because something is odd, or not to their taste.

When dealing with fellow humans such differences make for ongoing
battles. But when working with Claude Code, no problem, right?

Wrong.

Claude won't scream at me for being stupid, but Claude was trained on
all those other conventions, so though Claude wasn't screaming at me,
I could hear in the back of my head the humans behind the LLM's
training screaming at me that I was wrong. 

And that training was telling Claude that I was wrong.

One example: the installation and removal scripts in the `.deb` we
built are supposed to be bash scripts. Everyone knows that. But I had
Claude do them as Rust programs—that makes them more robust, at least
slightly testable, plus I know how to read Rust code.

So Claude did what I asked. But it would forget that was my decision
unless I reminded it. Even when it shouuld have noticed we were
already doing things oddly it could miss the point.


## Why This Worked

Or, why this worked as well as it did. (One runtime bug isn't too
bad.)

Claude is by no means perfect, it makes mistakes, it frequently misses
the obvious, and if I ask for the wrong thing I will get the wrong
thing.

But Claude Code is still pretty good. By and large what Claude Code
produces will be far more good than crap. Assuming I am a bit wise in
what I ask for, Claude Code will not produce nonsense.

One of the keys to using Claude it to manage its "context" (all the
data that gets fed into the front end of the LLM, which each time I hit
enter a still bigger context gets fed into the massive neural
network). If that gets too big the cost of using Claude seems to go up
and the quality goes down. A lot of what I was doing in this project
was learning how to manage what information Claude is working from.

Some people fall in love with their LLMs, think they are human, and
want them to live forever. In my case I was trying to be strategic
about when I should kill Claude. When should I throw away one Claude
context and start in on a new one? A new context with all
preconceptions gone, a clean slate, a *tabula rasa*, so I can direct
Claude to look at different files, ask different questions, and make
different requests.

I used this a bit like a metaphorical flashlight, shining light on the
specs from one direction and seeing what Claude could find. Switch it
off (new context) and shine the light from another direction. With
each perspective Claude will find different things. I could use Claude
to find problems in my work, but also to find problems in work done by
an earlier Claude context.

Claude is pretty good. Working on the specs it would make things both
better and worse. But it made things better faster than it made things
worse. 

Put another way, we were removing entropy faster than we were adding
entropy.

I do admit that at some point I was no longer reading the specs very
carefully. We were moving too fast for that, and the specs weren't
really for me anyway. They were for future Claude contexts to read.

Once we got into coding, the Rust compiler and Clippy policing stray
entropy. When I watched Claude Code's progress on a long task I would
see errors go by, places where Claude Code had made its best effort,
but Rust or Clippy said "no", and Claude had to go back and make
fixes, and try again until Rust was happy.

I also had Claude write extensive tests, and that was key. To do it
again, I think I would tell Claude to write the tests and the code
separately, so a different Claude context could look at the tests from
a more skeptical perspective. As it was the tests were mostly written
from the same understanding as wrote the code, making them at risk of
being tautological. Not that tautological tests are worthless, they
can spot regressions, but "QA" should be separate from programmers
(old fashioned idea, I know) so the Claude instances that write the code
should be distinct and given different instructions from the ones that
write the tests.

It was very important I keep thinking through this entire
process. (This was a lot of work on my part, honest.) Just a few
minutes ago I asked Claude Code how many lines of non-test vs test
code we had, I was told there were 32 non-test files with tests in
them!

No. These were files that ended with something like:

  ```
  // ── Tests ───────────────────────────────────────────────────────────
  
  #[cfg(test)]
  #[path = "application_tests.rs"]
  mod tests;
  ```

I knew that, but Claude's context did not. The human in a process like
this needs to stay in the loop, informed, and always thinking.

This also worked as well as it did because I could draw on an
embarrassingly many years of professional experience, across many
problem domains. I have never done a program quite like this one, and
Claude "knew" lots of stuff about how to solve it that I didn't, but I
am wiser.

Finally, I would not try this on Python. Python is far too happy to
defer bugs until runtime, in production, on real data.


## Lessons

It largely worked well, but could have been done better.

- Be specific about all the interfaces with the outside world, and
  examine them very carefully. I should have double checked all the
  interfaces out to Postfix. I should have come up with very skeptical
  instructions for Claude to check them, too.
  
- Write tests separately from functional code.

- Use Claude Code efficiently. Though this requires experience and is
  a rapidly changing landscape.
  
  For example, when sent off on a large task Claude Code will launch
  sub-agents to do portions of the work (search for specific
  information, make specific edits, etc.) By using lesser models than
  the current full Opus LLM (Sonnet or even the smaller Haiku) can not
  only save money, but be faster and better as the smaller models seem
  to be less dyslexic and less likely to run after a passing squirrel,
  so to speak. My telling Claude to do this was necessary, but I
  expect all of that to change as Anthropic further develops this
  product.


## Security

I don't trust Anthropic nor their Claude product.

First, LLMs mix programming with data, an inherently insecure thing to
do.

Second, I don't trust that Claude is fit-for-purpose. I know very well
that it has shortcomings, it *will* get things wrong.

Third, I don't trust that Anthropic will act in my best interest; they
are hoping to make a buck, and once they go public they will be
legally obligated to put investors' interests ahead of mine.

Fourth, I don't even know that Anthropic isn't actively malicious,
though I trust them far more than I would trust, say, the Chinese
company DeepSeek.

So why in **Hell** would I let Claude loose on my computer, executing
commands as it pleases (supposedly asking my permission first),
looking at any file it wants (supposedly asking my permission first),
and sending any data it wants to God-knows-what computers on the
internet?

I don't. 

A lot of the work involved here was setting up my development
environment.

I am doing all of this work in a complete Debian Linux environment
running inside a virtual machine running on top of another Debian
Linux environment. The script I use to fire up this VM wipes it back
to a previous snapshot every time it runs—erasing any changes that
might have been made. The script also does a passthrough of a specified
source directory from my host environment inside to a directory in the
VM. Claude is allowed to make persistent changes here, but I can look
at what it has done, and if I want I can do so from the perspective of
the host OS, running a copy of git that it has never touched.

I also have Claude Code's `~claude/.claude` bind-mounted to a
directory here in this directory. Huh?, `~claude`?? Yes, inside the VM
everything I do is as my user, and everything Claude Code does is as
another user, `claude`. Both Claude and I are in the `claude-collab`
group, and all the files created in this directory are owned by that
group.

It was a bit fiddly to get it all working, but it mostly does. Rust's
`cargo` messes up a little. When it does a build it creates a lock
file that is not owned by `claude-collab`, so after a `cargo clean`
and a build I have to `chgrp` that file. I'm not sure if this is a
`cargo` bug or something I am doing wrong.

This is not perfect security, but it seems pretty good, and it also
provides some defense against supply chain attacks on crates I use. It
certainly has to make attacking me more difficult than most other
developers out there.

Another point: I am not working on anything sensitive. Were this
proprietary and sensitive software, I would want to keep it off the
internet. As it is, Anthropic's servers have seen *everything* in this
repository.


## Cost

To use Claude Code one must be a paid subscriber to at least "Claude
Pro", I signed up on January 31st, just minutes before I started this,
and I am paying by the month, which means $20 will drain out of my
American Express card every month.

I finished this on February 18, so it cost me well under $20, right?

No. Like a free Claude account, Claude Pro is also limited. It seems
the limits are higher, but there are very real limits. Each session
has a limit (they seem to be around 4-hours long, but I have seen them
vary) and each week has a limit (I signed up at 11:59 AM EST on a
Saturday, so my weekly allotment will reset every Saturday. I think I
like that.)

I was using Claude Code far more heavily than the basic allotment
could handle.

As a new customer Anthropic offered me a free $50 credit for "extra
use", that I turned on. When my Claude Pro allotment ran out, it would
start to use that.

That wasn't enough.

Anthropic is perfectly happy to charge me for more! There is a monthly
limit I can adjust, and they will charge me up to that point. I managed
to set the auto-reload amount to $10, and then I watched my usage
climb. Every time I got close to my monthly limit, I bumped my limit up
by $10. It was like being at a really expensive laundromat and
periodically feeding a new $10 bill into the machine. And then another
and another.

How much?

At the moment my expenditure shows as $276.06. There was the
promotion, so $50.00 of that I didn't pay for, and I still have $9.25
of credit.

In the future I expect I will be more clever and less intense in how I
use Claude, and that should save some money. Also, if I am programming
on someone else's behalf, I'll make them pay for it. 

This stuff is not cheap. Or is it? I think we are in a loss-leader
mode, similar to when Uber was happily losing billions to drive real
taxis out of business. I am convinced Anthropic has spent far more on
me than I have paid them. I expect prices to rise, in the meantime,
this is an opportunity to learn at a discount.


## AI Hype

The opinionated parts of the world seem to be split into two camps.

1. The naysayers who will confidently tell you these chatbots are
   stochastic parrots that can't think, and this is all an
   unsustainable bubble.
   
2. The boosters who even more confidently (for they put lots of money
   where their mouths are) and say this technology is stunning and it will
   change the world.
   
   It'll be great, this is all wonderful, soon these things will be
   more intelligent than we are!
   
They are both right. Except the boosters have drunk too much of their
own Kool-Aid. This is an unsustainable bubble.

I can tell you much about the limitations of LLM chatbots, and I can
go on at great length about the problems they have already caused,
plus some scary guesses about problems yet to come.

This is a very powerful and a very dangerous technology. Most people
would be well advised to have nothing to do with it—were that
possible. And those who do play with it should be skeptical and very
careful.

But those parrots *are* very impressive.


## Credit Where Credit is Due, and Not My Idea

I have to give enormous credit to the Oxide and Friends podcast. It
isn't a podcast about AI, it is a podcast about many topics, from a
company that is building computer servers (using Rust!) so "on prem"
users who need to own their own hardware can have some of the
flexibility that the rest of the world has out in the silly "cloud".

In addition to using Rust and apparently being generally clever
people, they have also discovered that LLMs are useful and have said
enough good things about Claude Code to get me to try it. Thanks.

Further thanks to Steve Klabnik, who in addition to having written
"The Book" about the Rust programming language, also works for Oxide
Computer. Anyway, it seems that in a couple days over Christmas he had
Claude start writing a new programming language, Rue, and they made
impressive progress.

[Rue appears to be what Rust could have been, at least in
hindsight. I've always thought Rust was too big a language, sprinkled
with more "quality of life" syntactic sugar is reasonable to demand
programmers all learn. Maybe someday Rue will be everything Rust is,
but clean and elegant.]

Finally to my point, Steve's project gave me the idea that this was
even possible, having Claude write all the code for something
substantial. In some ways his problem is easier because it is pure
data-in-data-out, so he can give Claude clear goals, but it seemed
good enough for me to take a stab at it.
