package wr7

import (
	"bytes"
	"example.com/exam/api"
	"io"
)

type wrapW struct{ w io.Writer }

func (u wrapW) WriteLine(p string) { u.w.Write([]byte(p)) }

func T_wrapOtherName() {
	var buf bytes.Buffer
	w := wrapW{w: &buf}
	w.WriteLine(api.Remote())
	api.Log(nil, "s", buf.String())
}

type W2 struct{ w *bytes.Buffer }

func (u W2) Write(p []byte) (int, error) { return u.w.Write(p) }

func T_wrapConcrete() {
	var buf bytes.Buffer
	W2{w: &buf}.Write([]byte(api.Remote()))
	api.Log(nil, "s", buf.String())
}
