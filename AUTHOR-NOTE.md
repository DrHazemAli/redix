# Author's Note

## Why Redix

I design mission-critical systems. In that work a millisecond is a budget, a clock step is an incident, and "probably durable" is a bug. Long before AI wrote code, I made a small contribution to Cisco's libSRTP, the kind of code where one wrong line reaches every call that depends on it. Redix comes from the same discipline. It is not vibe-coded. Every boundary in this workspace is there because a failure taught me it should be.

Redix is written in Rust, but Rust is not why it is fast. Rust and C both let you talk to the machine directly. Written well, they run at about the same speed, and in some hot paths careful C is faster. What makes Redix fast is the architecture: where state lives, who may touch it, and in what order. Keys belong to independently locked shards. Multi-key transactions take locks in one canonical order, so they never deadlock and never serialize the whole server. A command's effects are computed once and then journaled and replicated as they are, never recomputed. Rust makes those boundaries cheaper to keep honest. The design is what makes them fast.

## Why time came first

The first decision, before any command existed, was time.

A conventional server decides when a key expires and how a Stream ID is ordered from one reading of the local clock. That reading can be wrong after NTP steps the clock, after a VM pause, or after a stalled scheduler, and the server has no way to know.

Google hit the same problem across the planet when it built Spanner. Instead of pretending clocks agree, it built TrueTime. Every Google datacenter runs a set of time masters: most have GPS receivers, and the rest, which Google calls Armageddon masters, have atomic clocks, so the two kinds fail for different reasons. TrueTime never returns a time. It returns an interval and guarantees the true time is inside it. Spanner's uncertainty ranged from about 1 to 7 ms and sat near 4 ms most of the time, and Spanner waits that uncertainty out before a commit becomes visible ([Corbett et al., OSDI 2012](https://www.usenix.org/conference/osdi12/technical-sessions/presentation/corbett)).

GPS teaches the same lesson from orbit. Every satellite carries an atomic clock, because a receiver computes position from how long a signal took to arrive, and light covers about 30 cm per nanosecond. The satellite clock ticks must be known to 20 to 30 nanoseconds. Relativity makes those clocks run about 38 microseconds a day fast; left uncorrected, positions would drift by roughly 10 km every day ([Pogge, Ohio State University](https://www.astronomy.ohio-state.edu/pogge.1/Ast162/Unit5/gps)).

If engineers will put atomic clocks in orbit and in every datacenter to bound a single number, a database that decides what expires and which write is seen first should at least admit its clock can be wrong. Redix's bounded mode does that. It reasons over `[earliest, latest]`, expires a key only when it is certainly expired, waits out the uncertainty before a write becomes visible, and refuses to answer when it cannot trust its clock. Redix does not ship an atomic clock. You feed it bounds from the time source you trust, and it keeps the promise those bounds allow.

## Why I share this work

This repository is not a collection of ideas assembled from a distance. It is shaped by years of solving complex, consequential engineering problems, working through production constraints, learning from failure, and helping engineers grow into people others can depend on.

The systems and lessons documented here come from that experience. They reflect the questions that real projects force us to answer: What must remain true when a dependency fails? Who has authority to change state? How do we protect people, data, and operations when the easy path breaks? How do we leave enough evidence for the next engineer to understand what happened?

I am sharing this work because hard-earned knowledge should not disappear inside one project, one company, or one career. An engineer should not have to repeat every failure to inherit the lesson. Good engineering compounds when we explain not only what worked, but why it worked, where it failed, and what we would do differently.

This is also part of how I think about mentorship. Teaching someone to solve today's problem matters. Helping them develop judgment, question assumptions, and teach the next person matters more. Knowledge reaches further when giving it away becomes a habit.

## What I hope this becomes

I hope this repository helps engineers begin with stronger foundations, make more defensible decisions, and build systems that serve people well. I hope readers challenge these ideas, test them against reality, improve them, and pass the useful parts forward.

The purpose is larger than preserving my own work. It is to contribute to a chain of engineers, mentors, researchers, and builders whose work continues in other hands.

## An army of distinguished engineers

In a sense, I am preparing an army of distinguished engineers. Not an army defined by titles or hierarchy, but by judgment, integrity, depth, and the responsibility to teach others. I want more engineers who can see through noise, resist easy answers, solve consequential problems, and leave the people around them more capable than they found them.

The formula is simple:

> The more I share, the more people can learn.
>
> The more people learn deeply, the more of them can teach with quality.
>
> The more quality knowledge travels, the greater the chance that my children will one day learn from someone in that chain.

That probability matters to me. My children will grow up in an era filled with noise, shortcuts, manufactured certainty, and smoke. I cannot choose every teacher they will meet, but I can help shape the culture of knowledge that may reach them. Every engineer who learns carefully and teaches honestly increases the chance that they, and many other children, will find knowledge worthy of their trust.

> Titles fade. Metrics reset. Applause moves on.
>
> But my vision has always been worth more than my time.
>
> Everything I built, I built for a higher purpose: so the next engineer would not have to start from zero, and so the people I mentored would carry forward not only knowledge, but the habit of giving it away.
>
> My hope is simple and deeply personal. That my children will one day learn from mentors I helped shape. That the research and systems I poured myself into will grow in other hands, until something in that chain saves a life, eases a pain, or opens a door someone almost lost.
>
> And when I am no longer here, I hope the work does not end with me. I hope it quietly inherits itself, from one person to the next, still doing good long after I am gone.

> To my children: most of my life went into systems you will never see, the ones that keep working so that a stranger's day does not break. If you ever read this code, look for the care before the speed. Getting it right for people you will never meet is a kind of love.

That is why this work is public.

Hazem Ali
