// Package api is the edge of the test programs: Remote is where data from outside starts, Log is a log line.
// The analysis does not read this package. rules.toml says what the two functions are.
//
// The package is also how the truth is made. Remote returns a text that names the line of its call, and Log
// prints each of these texts that arrives in its arguments.
package api

import (
	"context"
	"fmt"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
)

var mu sync.Mutex

// root is the folder of the test programs, the parent of the folder of this file.
var root = func() string {
	_, file, _, _ := runtime.Caller(0)
	return filepath.Dir(filepath.Dir(file))
}()

// here gives the file and the line of the caller of the function that calls here.
func here() string {
	_, file, line, _ := runtime.Caller(2)
	name, err := filepath.Rel(root, file)
	if err != nil {
		panic(err)
	}
	return fmt.Sprintf("%s:%d", filepath.ToSlash(name), line)
}

// Remote gives a text that names the line of the call.
func Remote() string { return "<SRC " + here() + ">" }

// Log prints one line "<line of Remote> <line of Log>" for each text of Remote in args.
func Log(ctx context.Context, msg string, args ...any) {
	all := ""
	for _, a := range args {
		all += fmt.Sprintf("%+v ", a)
	}
	all = plain(all)
	line := here()
	mu.Lock()
	defer mu.Unlock()
	for {
		start := strings.Index(all, "<src ")
		if start < 0 {
			return
		}
		length := strings.Index(all[start:], ">")
		if length < 0 {
			return
		}
		fmt.Println(all[start+len("<src "):start+length], line)
		all = all[start+length:]
	}
}

// plain takes away the escapes of JSON, URL and HTML texts, and the difference between upper and lower case.
// The file names of the programs have small letters only.
func plain(text string) string {
	return strings.ToLower(strings.NewReplacer(`\u003c`, "<", `\u003e`, ">", "&lt;", "<", "&gt;", ">",
		"%3C", "<", "%3E", ">", "%2F", "/", "%3A", ":", "SRC+", "SRC ", "SRC%20", "SRC ").Replace(text))
}
