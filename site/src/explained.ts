/** What each part of the feature list is for, by its title there, and its chapter in the guide. */
export const chapters: Record<string, { icon: string; guide: string; text: string }> = {
  "See the class": {
    icon: "plan",
    guide: "see",
    text: "Every desk where it really stands, with what is on its screen.",
  },
  "Help a student": {
    icon: "pointer",
    guide: "help",
    text: "Look closer, take the mouse, or ask everyone to look up.",
  },
  Talk: {
    icon: "message",
    guide: "talk",
    text: "Reach everyone without raising your voice, and hear from students who don’t like to raise theirs.",
  },
  Share: {
    icon: "share",
    guide: "share",
    text: "One screen for the whole class, without a projector.",
  },
  Files: {
    icon: "files",
    guide: "files",
    text: "Worksheets out at the start, finished work in at the end.",
  },
  Rules: {
    icon: "rules",
    guide: "rules",
    text: "What students can open, and for how long.",
  },
  "Run the PCs": {
    icon: "power",
    guide: "run",
    text: "The lab from your chair: switched on, quiet, and on the right page.",
  },
  "Record and report": {
    icon: "report",
    guide: "record",
    text: "What happened, kept only as long and as closely as your school allows.",
  },
  Manage: {
    icon: "settings",
    guide: "manage",
    text: "Who may do what, and on which PCs.",
  },
  Connect: {
    icon: "open",
    guide: "connect",
    text: "Your own storage and systems, if you want them. Roomwright needs none of these.",
  },
  Install: {
    icon: "download",
    guide: "start",
    text: "From one file to a whole lab.",
  },
};

/** One plain sentence or two for every feature. The build stops if one is missing. */
export const explained: Record<string, string> = {
  "SEE-01": "A new picture from each desk every second, or less often to spare the network.",
  "SEE-02": "Drag desks to where they stand, aisles included, or switch to a plain grid.",
  "SEE-03": "Zoom in and out, and set how often pictures come and how sharp they are.",
  "SEE-04": "F5 gets fresh pictures from everyone, and Ctrl+P holds them still.",
  "SEE-05": "Show one group, leave out PCs that are off, or search for a name.",
  "SEE-06": "For students with two monitors: only the main one, or both side by side.",
  "SEE-07": "F11 gives your whole screen to the room.",
  "SEE-08": "A desk without a picture says why, in words. It is never just a black box.",
  "SEE-09": "Keep a picture of one screen, or of everyone you chose, on your own PC.",
  "SEE-10":
    "Raised hands and whatever the rules stopped are listed at the side, longest wait first.",
  "SEE-11": "Pixel for pixel, for small print.",
  "SEE-12": "You find a student by name, and see at once who has dropped off the network.",
  "SEE-13": "When the next student signs in, their desk carries on by itself.",
  "SEE-14":
    "You ask, and the student decides. Whoever switches their camera on appears beside their screen, sees the same picture and can switch it off at any time.",

  "HLP-01": "One screen, large and moving, in a window of its own.",
  "HLP-02": "Show how it’s done on their PC. A banner tells the student that it is you.",
  "HLP-03":
    "For one desk or the whole class. If your PC drops off the network, everything unlocks.",
  "HLP-04": "One click, and every screen asks for attention. The work underneath stays as it was.",
  "HLP-05": "Copy on one side, paste on the other. Off until you turn it on for that session.",
  "HLP-06": "Press Alt+F4, or a whole sequence that you saved, on every chosen PC at once.",

  "TLK-01": "It appears on top of their work, and you see who has read it.",
  "TLK-02": "Choices, their own words or both. Copy the answers into a spreadsheet.",
  "TLK-03": "Keep the sentences you say every day, and see what you sent this lesson.",
  "TLK-04": "For instructions that everyone has to read before they go on.",
  "TLK-05": "A quiet way to ask for help. You see whose hand went up first.",
  "TLK-06": "Speak to every headset or loudspeaker in the lab, and see whose sound is off.",
  "TLK-07":
    "The student accepts first. A banner stays up while the line is open, and either of you can hang up.",
  "TLK-08":
    "Only during a call that the student accepted, and both of you see that it is recorded. Listen again, or save it as a WAV file.",

  "SHR-01": "They follow live what you do. Roomwright’s own windows are left out of the picture.",
  "SHR-02": "Let everyone see a good solution. The student is told for as long as it lasts.",
  "SHR-03": "Fill their screens, or give them a window and room to type along.",
  "SHR-04": "So that everyone watches and nobody plays.",
  "SHR-05": "Ask someone to the front without anyone getting up.",

  "FIL-01": "Drop worksheets on the class. You decide what happens to files with the same name.",
  "FIL-02": "The worksheet is open in front of everyone a moment later.",
  "FIL-03": "Ask for *.docx and get a folder for each student.",
  "FIL-04": "A PC that was away gets its files as soon as it is back.",
  "FIL-05": "Look before you copy. Deleted files go to the Recycle Bin, and students are told.",

  "RUL-01": "Only the text editor during an exam, and everything again afterwards.",
  "RUL-02": "Allow one encyclopedia, or block a single section of a site.",
  "RUL-03": "For words in a page’s title that have no place in the lesson.",
  "RUL-04": "For a test. The school’s own network and the connection to you stay.",
  "RUL-05": "Plain text files that you can pass on to the lab next door.",
  "RUL-06": "Lift them for a while, and put them back with one click.",
  "RUL-07": "Each by itself, for one PC or the whole lab.",
  "RUL-12": "Through standard Windows policy. The shortcut itself keeps working.",
  "RUL-08": "Students see how much is left, and can save in time.",
  "RUL-13": "Walk over, type it in, and the student can finish.",
  "RUL-09": "The student PC keeps them itself.",
  "RUL-10": "One set for the lab, and exceptions where you need them.",
  "RUL-11": "“Exam” or “Research” with one click, or every Tuesday at ten.",

  "RUN-01": "Start the lab before the lesson, and switch it off after. Students get a countdown.",
  "RUN-02": "For whoever forgot to, or for everyone at once.",
  "RUN-03": "A quiet room with one click. Afterwards everyone has their own volume back.",
  "RUN-04": "The same page on every screen, without spelling out the address.",
  "RUN-05": "See what is open and on how many PCs. Students can save before it closes.",
  "RUN-06": "A clean start for the next exercise.",

  "REC-01": "Students see a banner for as long as it records.",
  "REC-02": "A whole exam in a small file.",
  "REC-03": "Nothing is kept longer than you decided.",
  "REC-04": "Unreadable without your key, and playable anywhere once you export it.",
  "REC-05": "Watch it in any player, or go through it picture by picture.",
  "REP-01": "How long each program was really used. Off unless your school turns it on.",
  "REP-02": "Site names only, unless an administrator decides otherwise when installing.",
  "REP-03": "One student’s week, or one program across the lab.",
  "REP-04": "For your own lists, and your school’s.",
  "REP-05": "Old entries go away by themselves.",
  "REP-06": "For finding out why one PC is always slow. Off unless your school turns it on.",

  "MAN-01": "The lab shows up by itself. Add other PCs by name or address.",
  "MAN-02": "Where the console can’t reach a PC, the PC calls the console.",
  "MAN-03": "Each side checks the other’s key. There is no class password to leak.",
  "MAN-04": "Rooms, classes and rows inside each other, and names from a list you already have.",
  "MAN-05": "Colleagues can look after the same room. Only one has the mouse at a time.",
  "MAN-06": "The student PC checks them, so a changed console can’t do more than it may.",
  "MAN-07":
    "Teachers who share a PC sign in by name and find their own seating plan, rules, reports and settings. A password keeps others out.",
  "MAN-08":
    "Which drive is nearly full, and which PC lacks a program. Side by side for the whole class, and never with a password.",
  "MAN-09":
    "Command Prompt or PowerShell on a student’s PC, for administrators only. It is logged, and the student sees it.",
  "MAN-10": "Who did what, when, and whether it worked.",
  "MAN-11":
    "Whoever signs in to a Remote Desktop server gets a desk of their own, with their own screen, rules and reports.",
  "MAN-12":
    "An alarm says what is gone, from which PC, since when, and who was signed in. If the part turns up in another PC, its serial number gives it away.",

  "CON-01":
    "Several consoles write into one PostgreSQL database that you run, and a report can then be about every room. If the database is down, nothing gets lost.",
  "CON-02": "Straight to the school’s file server.",
  "CON-03":
    "New recordings go there by themselves, or only those you choose. With your school’s own account, and nothing passes through us.",
  "CON-04":
    "With a password or a key file. You confirm the server once, and after that nobody can take its place.",
  "CON-05":
    "Let your own scripts know when a hand goes up, a rule stops a program or a part goes missing. Every event is signed.",
  "CON-06": "Plain FTP isn’t offered, because it sends passwords openly.",

  "INS-01":
    "One file for both. It asks who uses the PC, and an enrolment file beside it does the rest.",
  "INS-02": "Set up a whole lab with one line in Group Policy or Intune.",
  "INS-03": "Every rule is taken back, and Windows is as it was before.",
  "INS-04": "What each one is for and how to use it, with pictures. Press F1, or read it here.",
  "INS-05": "Try everything on your own PC, with nobody else in the room.",
};
