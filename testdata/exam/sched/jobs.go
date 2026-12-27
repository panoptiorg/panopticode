package sched

import (
	"container/heap"
	"fmt"
	"strings"

	"example.com/exam/api"
)

type reportJob struct {
	recipient string
	password  string
}

func (reportJob) Name() string { return "report" }
func (j reportJob) Run(out *Journal) error {
	out.Add("report sent to " + j.recipient)
	return nil
}

type cleanupJob struct{ dir string }

func (cleanupJob) Name() string { return "cleanup" }
func (j cleanupJob) Run(out *Journal) error {
	return fmt.Errorf("cannot remove %s", j.dir)
}

func TRegisteredJobsByName() {
	r := NewRegistry()
	r.Register(reportJob{recipient: api.Remote(),
		password: api.Remote()})
	r.Register(cleanupJob{dir: api.Remote()})
	var reports, cleanups Journal
	_ = r.Run("report", &reports)
	err := r.Run("cleanup", &cleanups)
	api.Log(nil, "report journal", reports.Entries)
	api.Log(nil, "cleanup error", err)
	api.Log(nil, "cleanup journal", cleanups.Entries)
}

func TRunAllJoinsErrors() {
	r := NewRegistry()
	okArg := api.Remote()
	badArg := api.Remote()
	r.Register(Func{Title: "index", Body: func(j *Journal) error {
		j.Add("indexed " + okArg)
		return nil
	}})
	r.Register(Func{Title: "export", Body: func(*Journal) error {
		return fmt.Errorf("export of %s failed", badArg)
	}})
	var journal Journal
	err := r.RunAll(&journal)
	api.Log(nil, "errors", err)
	api.Log(nil, "journal", journal.Entries)
	api.Log(nil, "names", r.Names())
}

func TReRegisterReplaces() {
	r := NewRegistry()
	r.Register(reportJob{recipient: api.Remote()})
	r.Register(reportJob{recipient: api.Remote()})
	var j Journal
	_ = r.RunAll(&j)
	api.Log(nil, "after replace", strings.Join(j.Entries, ";"))
}

func TUnknownJobName() {
	r := NewRegistry()
	requested := api.Remote()
	arg := api.Remote()
	r.Register(cleanupJob{dir: arg})
	var j Journal
	err := r.Run(requested, &j)
	api.Log(nil, "unknown", err)
	api.Log(nil, "registered", r.Names())
}

type item struct {
	priority int
	data     string
}

type queue []item

func (q queue) Len() int           { return len(q) }
func (q queue) Less(i, j int) bool { return q[i].priority < q[j].priority }
func (q queue) Swap(i, j int)      { q[i], q[j] = q[j], q[i] }
func (q *queue) Push(x any)        { *q = append(*q, x.(item)) }
func (q *queue) Pop() any {
	old := *q
	n := len(old)
	it := old[n-1]
	*q = old[:n-1]
	return it
}

func TPriorityQueue() {
	q := &queue{}
	low := api.Remote()
	high := api.Remote()
	heap.Push(q, item{priority: 9, data: low})
	heap.Push(q, item{priority: 1, data: high})
	first := heap.Pop(q).(item)
	api.Log(nil, "runs first", first.data)
	second := heap.Pop(q).(item)
	api.Log(nil, "runs second", second.data)
}

type state int

const (
	queued state = iota
	running
	finished
)

func (s state) String() string { return [...]string{"queued", "running", "finished"}[s] }

type run struct {
	state  state
	input  string
	output string
}

func (r *run) step() bool {
	switch r.state {
	case queued:
		r.state = running
	case running:
		r.output = "processed:" + r.input
		r.input = ""
		r.state = finished
	default:
		return false
	}
	return true
}

func TStateMachine() {
	r := &run{input: api.Remote()}
	r.step()
	api.Log(nil, "while running", r.state, r.output)
	for r.step() {
	}
	api.Log(nil, "output", r.output)
	api.Log(nil, "input cleared", r.input)
}

type scheduler struct {
	ticks   int
	pending map[int][]func()
}

func (s *scheduler) after(n int, f func()) {
	s.pending[s.ticks+n] = append(s.pending[s.ticks+n], f)
}

func (s *scheduler) tick() {
	s.ticks++
	for _, f := range s.pending[s.ticks] {
		f()
	}
	delete(s.pending, s.ticks)
}

func TDelayedCallbacks() {
	s := &scheduler{pending: map[int][]func(){}}
	var mailbox []string
	reminder := api.Remote()
	followUp := api.Remote()
	s.after(1, func() { mailbox = append(mailbox, reminder) })
	s.after(3, func() { mailbox = append(mailbox, followUp) })
	s.tick()
	s.tick()
	api.Log(nil, "after two ticks", mailbox)
	s.tick()
	api.Log(nil, "after three ticks", mailbox[len(mailbox)-1])
}

type options struct {
	owner string
	queue string
	trace string
}

type option func(*options)

func withOwner(v string) option { return func(o *options) { o.owner = v } }
func withQueue(v string) option { return func(o *options) { o.queue = v } }
func withTrace(v string) option { return func(o *options) { o.trace = v } }

func newOptions(opts ...option) options {
	o := options{queue: "default"}
	for _, f := range opts {
		f(&o)
	}
	return o
}

func TFunctionalOptions() {
	o := newOptions(withOwner(api.Remote()), withTrace(
		api.Remote()))
	api.Log(nil, "owner", o.owner)
	api.Log(nil, "queue", o.queue)
	p := newOptions(withQueue(api.Remote()))
	api.Log(nil, "second", p)
	api.Log(nil, "second owner", p.owner)
}

type plan struct {
	steps []func(string) string
}

func (p plan) then(f func(string) string) plan {
	return plan{steps: append(p.steps[:len(p.steps):len(p.steps)], f)}
}

func (p plan) execute(in string) string {
	for _, s := range p.steps {
		in = s(in)
	}
	return in
}

func TPlanBranches() {
	base := plan{}.then(strings.TrimSpace)
	keep := base.then(func(s string) string { return "[" + s + "]" })
	drop := base.then(func(string) string { return "dropped" })
	a := api.Remote()
	b := api.Remote()
	api.Log(nil, "kept", keep.execute(a))
	api.Log(nil, "dropped", drop.execute(b))
}

type dependency struct {
	name  string
	after []*dependency
	value string
}

func resolve(d *dependency, done map[string]bool, out *[]string) {
	if done[d.name] {
		return
	}
	done[d.name] = true
	for _, a := range d.after {
		resolve(a, done, out)
	}
	*out = append(*out, d.value)
}

func TDependencyOrder() {
	fetch := &dependency{name: "fetch", value: api.Remote()}
	parse := &dependency{name: "parse", value: "parse-step", after: []*dependency{fetch}}
	store := &dependency{name: "store", value: api.Remote(), after: []*dependency{parse, fetch}}
	orphan := &dependency{name: "orphan", value: api.Remote()}
	var order []string
	resolve(store, map[string]bool{}, &order)
	api.Log(nil, "plan", order)
	api.Log(nil, "plan head", order[0])
	api.Log(nil, "plan middle", order[1])
	api.Log(nil, "orphan", orphan.name)
}
