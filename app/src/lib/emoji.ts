// A hand-picked set with the words people search for. Windows has the complete one under Win + .

const data = `
👍 thumbs up yes like|👎 thumbs down no dislike|❤️ heart love red|😂 joy laugh tears|🤣 rofl rolling laugh|😭 sob cry loud|🔥 fire lit hot|💀 skull dead|🙏 pray thanks please|👀 eyes look
🎉 tada party celebrate|✅ check done yes|❌ cross no wrong|💯 hundred perfect|🫡 salute yes sir|🤔 thinking hmm|😅 sweat smile phew|😊 blush happy smile|😍 heart eyes love|🥰 smiling hearts love
😀 grin happy|😁 beam grin teeth|😄 smile happy|😆 laughing squint|🙂 slight smile|🙃 upside down|😉 wink|😋 yum tongue tasty|😎 cool sunglasses|🤩 star struck wow
🥳 partying birthday|😏 smirk|😒 unamused meh|😞 disappointed sad|😔 pensive sad|😟 worried|😕 confused|🙁 frown sad|😣 persevere|😖 confounded
😫 tired|😩 weary|🥺 pleading puppy eyes|😢 cry sad tear|😤 triumph huff|😠 angry|😡 rage mad|🤬 swearing cursing|🤯 mind blown exploding|😳 flushed embarrassed
🥵 hot sweating|🥶 cold freezing|😱 scream scared|😨 fearful|😰 anxious sweat|😥 relieved sad|😓 downcast sweat|🤗 hug|🤭 giggle oops|🤫 shush quiet
🤥 liar pinocchio|😶 speechless no mouth|😐 neutral|😑 expressionless|😬 grimace awkward|🙄 eye roll|😯 hushed|😮 surprised wow open mouth|😲 astonished|🥱 yawn bored
😴 sleeping zzz|🤤 drool|😪 sleepy|😵 dizzy|🤐 zipper mouth|🥴 woozy drunk|🤢 sick nauseated|🤮 vomit puke|🤧 sneeze|😷 mask ill
🤒 fever ill|🤕 hurt bandage|🤑 money face rich|🤠 cowboy|😈 devil evil|👿 imp angry devil|👻 ghost boo|👽 alien|🤖 robot bot|💩 poop
🤡 clown|😺 cat smile|🙈 see no evil monkey|🙉 hear no evil monkey|🙊 speak no evil monkey|🫠 melting|🫣 peeking|🫢 gasp hand|🫥 invisible dotted|🧐 monocle inspect
👋 wave hello bye|🤚 raised hand back|✋ high five stop|👌 ok perfect|🤌 pinched italian|🤏 tiny small pinch|✌️ peace victory|🤞 fingers crossed luck|🤟 love you gesture|🤘 rock on horns
🤙 call me shaka|👈 point left|👉 point right|👆 point up|👇 point down|☝️ one index up|👏 clap applause|🙌 raise hands praise|🤝 handshake deal|💪 muscle strong flex
🫶 heart hands|🤷 shrug dunno|🤦 facepalm|🙋 raise hand question|🏃 run|💃 dance|🕺 dance disco|🧠 brain smart|👑 crown king queen|💍 ring
🧡 orange heart|💛 yellow heart|💚 green heart|💙 blue heart|💜 purple heart|🖤 black heart|🤍 white heart|💔 broken heart|💕 two hearts|✨ sparkles shiny
⭐ star|🌟 glowing star|💫 dizzy star|⚡ lightning fast zap|💥 boom explosion|💢 anger|💦 sweat drops splash|💤 sleep zzz|🎵 music note|🎶 music notes
🎮 game controller gaming|🕹️ joystick arcade|🎲 dice game|🎯 bullseye target|🏆 trophy win|🥇 gold first medal|🥈 silver second|🥉 bronze third|⚽ football soccer|🏀 basketball
🎧 headphones music|🎤 microphone sing|🎬 movie film clapper|📺 tv|💻 laptop computer|🖥️ desktop pc|⌨️ keyboard|🖱️ mouse|📱 phone|📷 camera photo
💡 idea light bulb|🔧 wrench fix|🔨 hammer build|⚙️ gear settings|🐛 bug|🚀 rocket launch ship|🛠️ tools|📌 pin|📎 paperclip|🔗 link
📝 memo note write|📅 calendar date|⏰ alarm clock time|⏳ hourglass wait|🔔 bell notification|🔇 mute silent|🔒 lock secure|🔑 key|🗑️ trash delete|💰 money bag
🍕 pizza|🍔 burger|🍟 fries|🌮 taco|🍜 noodles ramen|🍣 sushi|🍿 popcorn|🍩 donut|🍪 cookie|🎂 cake birthday
🍎 apple|🍌 banana|🍓 strawberry|🍑 peach|🥑 avocado|🌶️ chili spicy|☕ coffee tea|🍺 beer|🍻 cheers beers|🍷 wine
🐶 dog|🐱 cat|🐭 mouse animal|🐰 rabbit bunny|🦊 fox|🐻 bear|🐼 panda|🐸 frog|🐵 monkey|🐔 chicken
🐧 penguin|🦆 duck|🦉 owl|🐝 bee|🦋 butterfly|🐢 turtle|🐍 snake|🐙 octopus|🐟 fish|🦈 shark
☀️ sun sunny|🌙 moon night|☁️ cloud|🌧️ rain|⛈️ storm thunder|❄️ snow cold|🌈 rainbow|🌊 wave ocean sea|🌍 earth world|🌸 blossom flower
🌹 rose|🌻 sunflower|🍀 clover luck|🌲 tree|🌵 cactus|🍂 autumn leaves|🏠 house home|🏖️ beach holiday|⛺ tent camping|🚗 car
🚲 bike|✈️ plane travel|🚂 train|🛸 ufo|🎁 gift present|🎈 balloon|🎃 pumpkin halloween|🎄 christmas tree|🎅 santa|❓ question
❗ exclamation important|⚠️ warning|🚫 forbidden no|♻️ recycle|➕ plus|➖ minus|➡️ right arrow|⬅️ left arrow|⬆️ up arrow|⬇️ down arrow
🟢 green circle|🟡 yellow circle|🔴 red circle|🔵 blue circle|🏁 finish flag race|🚩 red flag|🏳️‍🌈 pride rainbow flag|🏴‍☠️ pirate flag|1️⃣ one|2️⃣ two|3️⃣ three
`

interface Emoji {
  char: string
  name: string
  words: string[]
}

const all: Emoji[] = data
  .trim()
  .split(/[|\n]/)
  .map((entry) => {
    const [char, ...words] = entry.split(' ')
    return { char: char!, name: words.join(' '), words }
  })

/** Matches where every word is the start of a keyword, best matches first. */
export function searchEmoji(query: string, limit: number): Emoji[] {
  const wanted = query.toLowerCase().split(/[\s_]+/).filter(Boolean)
  if (!wanted.length) return all.slice(0, limit)
  return all
    .filter((emoji) => wanted.every((w) => emoji.words.some((word) => word.startsWith(w))))
    .sort((a, b) => Number(b.name.startsWith(wanted[0]!)) - Number(a.name.startsWith(wanted[0]!)))
    .slice(0, limit)
}
