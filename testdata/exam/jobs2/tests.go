package jobs2

import (
	"container/heap"
	"errors"
	"strings"
	"sync"

	"example.com/exam/api"
	"example.com/exam/jobs2/export"
)

func TScheduledTasksResults() {
	s := &Scheduler{}
	owner := api.Remote()
	secret := api.Remote()
	s.Register(funcTask{name: "digest", fn: func() (string, error) { return "for " + owner, nil }})
	s.Register(funcTask{name: "sync", fn: func() (string, error) { return "", errors.New("denied for " + secret) }})
	s.RunAll()
	api.Log(nil, "digest", s.out["digest"])
	api.Log(nil, "sync", s.out["sync"])
	api.Log(nil, "errors", s.errs)
}

func TDepartmentLimitExceeded() {
	l := &Limits{byDep: map[string]*Limit{"it": {Max: 10, Owner: api.Remote()}}}
	okReason := api.Remote()
	bigReason := api.Remote()
	first := l.Spend("it", 3, okReason)
	second := l.Spend("it", 30, bigReason)
	api.Log(nil, "first", first)
	api.Log(nil, "second", second)
	api.Log(nil, "history", l.History())
}

func TExportForTwoTeams() {
	src := export.Source{
		Dept:     "ops",
		Manager:  api.Remote(),
		Budget:   api.Remote(),
		Comments: []string{api.Remote()},
	}
	api.Log(nil, "public", export.Encode(export.ToPublic(src)))
	api.Log(nil, "finance", export.Encode(export.ToFinance(src)))
}

type job struct {
	prio    int
	payload string
}

type jobHeap []job

func (h jobHeap) Len() int           { return len(h) }
func (h jobHeap) Less(i, j int) bool { return h[i].prio < h[j].prio }
func (h jobHeap) Swap(i, j int)      { h[i], h[j] = h[j], h[i] }
func (h *jobHeap) Push(x any)        { *h = append(*h, x.(job)) }
func (h *jobHeap) Pop() any {
	old := *h
	n := len(old)
	x := old[n-1]
	*h = old[:n-1]
	return x
}

func TPriorityQueue() {
	h := &jobHeap{}
	heap.Push(h, job{prio: 5, payload: api.Remote()})
	heap.Push(h, job{prio: 1, payload: "heartbeat"})
	first := heap.Pop(h).(job)
	second := heap.Pop(h).(job)
	api.Log(nil, "first", first)
	api.Log(nil, "second", second.payload)
}

func TFanOutWorkers() {
	inputs := []string{api.Remote(),
		api.Remote()}
	out := make([]string, len(inputs))
	var wg sync.WaitGroup
	for i, in := range inputs {
		wg.Add(1)
		go func(i int, in string) {
			defer wg.Done()
			out[i] = "done:" + in
		}(i, in)
	}
	wg.Wait()
	api.Log(nil, "zero", out[0])
	api.Log(nil, "size", len(out))
}

func TRunOnce() {
	var once sync.Once
	var target string
	for _, v := range []func() string{
		func() string { return api.Remote() },
		func() string { return api.Remote() },
	} {
		once.Do(func() { target = v() })
	}
	api.Log(nil, "target", target)
}

func TRetryKeepsLastError() {
	attempts := 0
	call := func(arg string) error {
		attempts++
		if attempts < 3 {
			return errors.New("temporary: attempt")
		}
		return errors.New("final: " + arg)
	}
	payload := api.Remote()
	var errs []error
	for range 3 {
		errs = append(errs, call(payload))
	}
	api.Log(nil, "first", errs[0])
	api.Log(nil, "last", errs[2])
}

func TPanicRecovered() {
	run := func(name, input string) (msg string) {
		defer func() {
			if r := recover(); r != nil {
				msg = name + " crashed: " + r.(string)
			}
		}()
		panic("bad input " + input)
	}
	out := run("cleanup", api.Remote())
	tag := run(strings.ToUpper("report"), "none")
	api.Log(nil, "out", out)
	api.Log(nil, "tag", tag)
}

func TDisabledTaskNeverRuns() {
	const enabled = false
	params := map[string]string{"mode": "safe", "who": api.Remote()}
	s := &Scheduler{}
	if enabled {
		s.Register(funcTask{name: "purge", fn: func() (string, error) { return params["who"], nil }})
	}
	s.Register(funcTask{name: "mode", fn: func() (string, error) { return params["mode"], nil }})
	s.RunAll()
	api.Log(nil, "results", s.out)
	api.Log(nil, "params", params)
}
