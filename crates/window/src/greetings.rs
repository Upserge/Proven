//! What the page of a new chat says. The person asked for a different one each time.
use std::hash::{BuildHasher, RandomState};

pub const ALL: &[&str] = &[
    // Work.
    "What are we working on?",
    "What are we building today?",
    "What's on the workbench?",
    "What needs fixing?",
    "What should exist by tonight?",
    "Which bug goes first?",
    "What's next on the list?",
    "Where did we leave off?",
    "Pick a thread, any thread",
    "Let's make something that works",
    "Got a stubborn one for me?",
    "What would make today a good day?",
    "Tell me about the tricky part",
    "What's the smallest useful step?",
    "Let's cross something off",
    "What have you been putting off?",
    "Shall we tidy something up?",
    "Bring me your messiest folder",
    "What deserves a second look?",
    "Time to ship something?",
    // Ideas.
    "Got an idea? Let's try it",
    "What if we just started?",
    "What are you curious about?",
    "Half an idea is plenty",
    "Think out loud, I'm listening",
    "What's been on your mind?",
    "Start anywhere",
    "Ask the odd question",
    "What would you try if it were easy?",
    "Let's see where this goes",
    "Sketch it in words",
    "What's worth figuring out?",
    "Big plan or small tweak?",
    "Let's poke at something",
    // Welcome.
    "Good to see you",
    "Hello again",
    "Ready when you are",
    "Right, where were we?",
    "Fresh page, fresh start",
    "A clean slate awaits",
    "Pull up a chair",
    "Back at it",
    "The floor is yours",
    "After you",
    "All ears",
    "At your service",
    "Here we go",
    "Nice timing",
    // Play.
    "Coffee first, or straight in?",
    "Sleeves rolled up",
    "The cursor blinks. Your move",
    "Adventure or errands?",
    "Tabs or spaces? Kidding",
    "It worked on my machine",
    "Have you tried turning it on?",
    "One does not simply merge on Friday",
    "Rubber duck reporting for duty",
    "No semicolons were harmed yet",
    "Plot twist: it compiles",
    "Today's forecast: green checks",
    "There are no silly questions here",
    "Let's cause some progress",
    // Proven's own.
    "What shall we prove today?",
    "Trust, but verify",
    "Let's get it right",
    "Show your work, I'll show mine",
    "Measure twice, commit once",
    "Slow is smooth, smooth is fast",
    "Every big thing started as a blank page",
    "First things first",
];

/// Another greeting than the last one.
pub fn next(last: &str) -> &'static str {
    // The standard library makes these keys at random, so nothing else is needed for it.
    let any = RandomState::new().hash_one(last) as usize;
    let at = any % ALL.len();
    if ALL[at] == last {
        ALL[(at + 1) % ALL.len()]
    } else {
        ALL[at]
    }
}
