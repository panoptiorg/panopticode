package httpmw

import (
	"fmt"
	"net/http"

	"example.com/exam/api"
)

type statusWriter struct {
	http.ResponseWriter
	status int
	sent   []byte
}

func (s *statusWriter) WriteHeader(code int) {
	s.status = code
	s.ResponseWriter.WriteHeader(code)
}

func (s *statusWriter) Write(p []byte) (int, error) {
	s.sent = append(s.sent, p...)
	return s.ResponseWriter.Write(p)
}

func AccessLog(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		sw := &statusWriter{ResponseWriter: w, status: http.StatusOK}
		next.ServeHTTP(sw, r)
		api.Log(r.Context(), "access", r.Method, r.URL.Path, sw.status)
		api.Log(r.Context(), "access body", string(sw.sent))
	})
}

type PanicError struct {
	Path  string
	Cause any
}

func (p PanicError) Error() string { return fmt.Sprintf("panic on %s: %v", p.Path, p.Cause) }

func Recover(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		defer func() {
			if rec := recover(); rec != nil {
				err := PanicError{Path: r.URL.Path, Cause: rec}
				api.Log(r.Context(), "recovered", err)
				http.Error(w, "internal error", http.StatusInternalServerError)
			}
		}()
		next.ServeHTTP(w, r)
	})
}
