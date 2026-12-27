//! What the made-up students write.

pub struct Essay {
    pub title: &'static str,
    pub text: &'static str,
}

pub const ESSAYS: [Essay; 6] = [
    Essay {
        title: "The water cycle",
        text: "Water never stops moving. The sun warms the sea, and some of the water turns \
into vapour. Warm air is light, so it rises and takes the vapour along.\n\nHigh up it is cold. \
The vapour turns back into tiny drops, and many drops together make a cloud. When the drops get \
too heavy, they fall as rain or snow.\n\nThe rain runs into streams and rivers, and the rivers \
carry it back to the sea. Then everything starts all over again.\n\nSome water takes a longer \
way. It sinks into the ground and can stay there for thousands of years before it comes out of a \
spring.",
    },
    Essay {
        title: "Where rain comes from",
        text: "When I was small I thought that clouds were made of cotton. Now I know that they \
are made of water.\n\nI tried it out at home. I put warm water in a jar and a plate with ice on \
top. After five minutes there were drops under the plate. That is how rain is made, only much \
higher up.\n\nIt does not rain everywhere the same. Air that comes from the sea is wet. When it \
has to climb over mountains it gets cold and lets the rain go. That is why one side of a mountain \
is green and the other side is dry.",
    },
    Essay {
        title: "A drop goes on a journey",
        text: "Hello, I am a drop. Yesterday I was still lying in the sea between two million \
other drops. Then the sun came out and I got so warm that I floated up into the air. Nobody could \
see me any more!\n\nIt was cold up there. I held on to a grain of dust, and more and more drops \
came and held on to me. We were a cloud.\n\nThe wind pushed us over the land. We got heavier and \
heavier, and then we fell, right onto a school. A girl stuck her tongue out and nearly caught me. \
Now I am in a puddle and wait for the sun.",
    },
    Essay {
        title: "Why rivers never run dry",
        text: "A river flows day and night, even if it has not rained for weeks. Where does all \
the water come from?\n\nPart of the rain does not run off at once. It sinks into the ground \
between the grains of sand until it meets rock or clay. There it collects and moves on slowly, \
often only one metre a day.\n\nWhere the layer comes to the surface there is a spring. So the \
river still gets water that fell as rain long ago. In the mountains the snow helps as well, \
because it melts little by little.",
    },
    Essay {
        title: "Water on the move",
        text: "Our question: where is all the water on Earth?\n\n1. Nearly all of it is in the \
sea, and it is salty.\n2. Most of the fresh water is ice at the poles and in glaciers.\n3. A lot \
is under the ground.\n4. Rivers and lakes hold only a very small part. If all the water on Earth \
was in a bucket, the rivers would be less than a drop.\n\nThat is why we should look after them. \
We found out that our town takes its water from a well that is 80 metres deep.",
    },
    Essay {
        title: "Snow, hail and dew",
        text: "Not only rain comes out of the air.\n\nSnow: when it is very cold, the vapour \
turns into ice at once. The crystals always have six arms.\n\nHail: strong wind in a storm throws \
the drops up again and again. Each time they get a new layer of ice, like an onion.\n\nDew: at \
night the grass gets colder than the air, and the water in the air settles on it. In the morning \
your shoes get wet although it has not rained.",
    },
];

pub const CODE: &str = "\
# How much rain fell this week?
days = [\"Mon\", \"Tue\", \"Wed\", \"Thu\", \"Fri\"]
rain = [4, 0, 11, 7, 2]

for day, amount in zip(days, rain):
    print(day, \"#\" * amount)

total = sum(rain)
print(\"Altogether\", total, \"mm\")

wettest = days[rain.index(max(rain))]
print(\"Most of it on\", wettest)

if total > 20:
    print(\"Take an umbrella next week as well.\")
else:
    print(\"The garden needs some water.\")
";

/// What someone says who answers in their own words. It has to fit any question.
pub const REMARKS: [&str; 8] = [
    "I think so",
    "Not sure yet",
    "Yes, I'm done",
    "Can you show me again?",
    "Nearly finished",
    "I'd like to try once more",
    "Yes, it was easy",
    "I need a bit more time",
];
