// Package dump keeps raw requests and answers for the support team.
package dump

import (
	"bytes"
	"io"
	"net/http"
	"sync"
)

type Record struct {
	Method   string
	Path     string
	Auth     string
	Request  string
	Response string
	Status   int
}

type Store struct {
	mu    sync.Mutex
	items []Record
}

func (s *Store) Add(r Record) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.items = append(s.items, r)
}

func (s *Store) All() []Record {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]Record(nil), s.items...)
}

func (s *Store) Last() Record {
	all := s.All()
	if len(all) == 0 {
		return Record{}
	}
	return all[len(all)-1]
}

type Recorder struct {
	Next  http.RoundTripper
	Store *Store
}

func (d Recorder) RoundTrip(r *http.Request) (*http.Response, error) {
	rec := Record{Method: r.Method, Path: r.URL.Path, Auth: r.Header.Get("Authorization")}
	if r.Body != nil {
		b, err := io.ReadAll(r.Body)
		if err != nil {
			return nil, err
		}
		rec.Request = string(b)
		r.Body = io.NopCloser(bytes.NewReader(b))
	}
	resp, err := d.Next.RoundTrip(r)
	if err != nil {
		return nil, err
	}
	b, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, err
	}
	resp.Body = io.NopCloser(bytes.NewReader(b))
	rec.Response = string(b)
	rec.Status = resp.StatusCode
	d.Store.Add(rec)
	return resp, nil
}
