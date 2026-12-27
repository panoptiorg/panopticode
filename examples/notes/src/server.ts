import express from "express";
import { log } from "./log.js";
import { NotesController } from "./notes.js";

const app = express();
const notes = new NotesController();

app.use(express.json());
app.get("/notes", notes.list);
app.get("/notes/:id", notes.show);
app.post("/notes", (req, res) => notes.create(req, res));

app.listen(3000, () => log.info("started"));
