import { expect, test } from "bun:test";
import { sessionWords, subjectOf } from "../../../web/src/lib/subject";

const task = "Task from you (purrbot task a681ecd8): Add up what one of each costs\n\nFrom prices.txt.\n\nDo the task.";
const room = (name: string) => `You are Siam in the purrbot room "${name}". People in the room: you (Siam), the human.\n`;

test("a task's session is called like the task, a room's like the room", () => {
  expect(subjectOf(task)).toBe("Add up what one of each costs");
  expect(subjectOf(room('Moving "day"'))).toBe('Moving "day"');
  for (const plain of ["Task from you: buy tea", 'You are in the purrbot room "x', "Task from you (purrbot task 1): \n\nx", "Good morning"]) expect(subjectOf(plain)).toBeUndefined();
});

test("sessions begun with the new words are known too, and the old ones still", () => {
  expect(subjectOf(task.replace("purrbot", "purrclaws"))).toBe("Add up what one of each costs");
  expect(subjectOf(room("Desk").replace("purrbot", "purrclaws"))).toBe("Desk");
});

test("a title of its own wins, and a long room name is read from the longer first prompt", () => {
  expect(sessionWords({ customTitle: "Tonight", summary: task.slice(0, 120), firstPrompt: task })).toBe("Tonight");
  const long = "Everything that has to happen before the machine is switched off at midnight";
  expect(sessionWords({ summary: room(long).slice(0, 120), firstPrompt: room(long).slice(0, 200) })).toBe(long);
  expect(sessionWords({ summary: "What the engine called it", firstPrompt: room("x") })).toBe("What the engine called it");
  expect(sessionWords({ summary: "Good morning", firstPrompt: "Good morning, all" })).toBe("Good morning");
  expect(sessionWords({})).toBe("");
});
