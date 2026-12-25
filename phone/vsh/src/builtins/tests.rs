use crate::frame::{Decoder, Frame, HOSTREQ, MAX_PAYLOAD};
use crate::testing::{folder, run_in, shell};

fn check(name: &str, lines: &[(&str, i32, &str)]) {
    let mut shell = shell(&folder(name));
    for (line, status, output) in lines {
        let (code, out, err) = run_in(&mut shell, line);
        assert_eq!((code, format!("{out}{err}").as_str()), (*status, *output), "{line}");
    }
}

#[test]
fn text() {
    check("text", &[
        ("printf 'b 2\\na 10\\nc 1\\na 10' > f; sort f | uniq -c", 0, "      2 a 10\n      1 b 2\n      1 c 1\n"),
        ("sort -k2n f | head -1; sort -rn -k 2 f | tail -1; sort -u f | wc -l", 0, "c 1\nc 1\n3\n"),
        ("wc f; wc -c < f", 0, "       3       8      17 f\n17\n"),
        ("tail -n +3 f; echo; tail -c 4 f; echo; head -c 3 f; head -n0 f", 0, "c 1\na 10\na 10\nb 2"),
        ("cut -d ' ' -f 2 f | tr '\\n' ,; cut -c 1,3- f | head -1", 0, "2,10,1,10,b2\n"),
        ("echo 'aabb  CC' | tr -s 'ab '; echo Hi | tr '[:upper:]' '[:lower:]'; echo a-b | tr -d a-; echo x1y | tr -c '0-9\\n' _", 0, "ab CC\nhi\nb\n_1_\n"),
        ("printf 'a\\142\\0\\377' | xxd", 0, "00000000: 6162 00ff                                ab..\n"),
        ("echo hi | tee a b | cat - a; cat b", 0, "hi\nhi\nhi\n"),
        ("printf '%05.1f|%-4s|%x|%3d%%\\n' 2.25 ab 255 7", 0, "002.2|ab  |ff|  7%\n"),
        ("printf '%s-%s\\n' a b c", 0, "a-b\nc-\n"),
        ("echo -e 'a\\tb\\x21\\c'; echo -n x", 0, "a\tb!x"),
    ]);
}

#[test]
fn characters() {
    check("characters", &[
        ("printf '105 lines\\r\\n' | tr -d '\\015'; printf 'a\\0b0c\\n' | tr '\\000' _; echo X | tr X '\\101'; printf 'a b' | tr '\\040' '\\012'", 0,
            "105 lines\na_b0c\nA\na\nb"),
        ("printf 'f\\fv\\va\\ab\\b' | tr -d '\\f\\v\\a\\b'; echo; printf 'hello World 123\\1\\n' | tr -cd '\\11\\12\\15\\40-\\176'; echo abcd | tr 'a-\\143' x", 0,
            "fvab\nhello World 123\nxxxd\n"),
        ("echo 'a4 a78' | tr '\\644\\78' xyz; echo 'c:\\d' | tr '\\' /; echo 1-2 | tr - _; echo 'a[b]' | tr '[]' '()'", 0, "ay a7z\nc:/d\n1_2\na(b)\n"),
        ("echo 'some  words, here' | tr -cs 'A-Za-z' '[\\n*]'; echo abcdef | tr a-f '[x*3]y'; echo abcdef | tr a-f '[x*]z'; echo 'aa  bb' | tr -cs 'a-z\\n'", 0,
            "some\nwords\nhere\nxxxyyy\nxxxxxz\naa bb\n"),
        // What is not UTF-8 stays as it is, and a byte can be named.
        ("printf 'a\\351\\303\\251' | tr $'\\351' e | xxd | cut -c 11-19; printf 'a\\351b' | { read -d $'\\351' x; echo $x; cat; }", 0, "6165 c3a9\na\nb"),
        ("printf 'a\\377b' | tr ab xy | xxd; printf 'a\\303\\251b\\377' | tr -d '\\200-\\377'; printf ' caf\\303\\251\\n' | tr \u{e9} e; printf 'a\\tb \\1c' | tr -cd '[:graph:]'", 0,
            "00000000: 78ff 79                                  x.y\nab cafe\nabc"),
        ("tr z-a x; tr '[:foo:]' x; tr '[x*]' y; tr a", 1,
            "tr: a range ends before it begins\ntr: no such class: [:foo:]\ntr: [x*] is for the second set\ntr: needs a second set\n"),
    ]);
}

#[test]
fn options_given_more_than_once() {
    check("repeated", &[
        ("printf 'a\\nb\\nc\\n' > f; grep -e a -e b f; grep -ve a -e b f; grep -c -e a -e 'c\nb' f", 0, "a\nb\nc\n3\n"),
        ("printf 'a 2\\nb 1\\na 1\\n' > s; sort -k1,1 -k2,2n s; echo; sort -k2,2n -k1,1r s; echo; sort -k1,1 -k2,2nr s", 0,
            "a 1\na 2\nb 1\n\nb 1\na 1\na 2\n\na 2\na 1\nb 1\n"),
        // The letters of a key are its own: lines that are equal by it stay in order.
        ("printf 'x 10\\ny 9\\nx 9\\n' > s; sort -k2,2nr s; echo; sort -r -k2,2n s; echo; sort -rnk2 s", 0, "x 10\nx 9\ny 9\n\ny 9\nx 9\nx 10\n\nx 10\ny 9\nx 9\n"),
        ("printf 'a:3:x\\nb:1:y\\nc:2:x\\nd::x\\ne\\n' | sort -t: -k3,3 -k2,2nr; printf 'a  z\\nb y\\n' | sort -k2; printf 'a 1\\nb 1\\na 2\\n' | sort -uk2,2", 0,
            "e\na:3:x\nc:2:x\nd::x\nb:1:y\na  z\nb y\na 1\na 2\n"),
        ("printf '10.1.2\\n9.1.1\\n-3\\n' | sort -n; printf 'b\\n_\\nA\\n' | sort -f; sort -k0 s", 1, "-3\n9.1.1\n10.1.2\nA\nb\n_\nsort: fields are counted from 1\n"),
        ("mkdir d; head -c 30 /dev/zero > d/x; head -c 3000 /dev/zero > d/y; find d -type f -size +20c -size -1k; find d -type f -type d", 0, "d/x\n"),
        ("printf 'a:b:c\\n' | cut -d: -f1 -f3 2> /dev/null | grep -cx c; h() { :; }; alias a=b; compgen -A function -A alias", 0, "0\na\nh\n"),
        ("echo -e -E 'a\\tb'; echo -E -e 'a\\tb'; seq 5 | head -n 1 -n 2; seq 5 | head -c 3 -n1", 0, "a\\tb\na\tb\n1\n2\n1\n"),
    ]);
}

#[test]
fn addresses_that_the_page_opens() {
    let mut shell = shell(&folder("addresses"));
    let longest = format!("https://example.com/{}", "a".repeat(MAX_PAYLOAD - "open https://example.com/".len()));
    for address in ["https://example.com/?a=1&b=%20#c", "HTTP://example.com", &longest] {
        assert_eq!(run_in(&mut shell, &format!("open '{address}'")), (0, "".into(), "".into()));
        let sent = Decoder::default().push(&shell.tty.outbox().take_now()).unwrap();
        assert_eq!(sent, [Frame { kind: HOSTREQ, pane: 1, payload: format!("open {address}").into_bytes() }]);
    }
    let refused = |what: &str| format!("open: no app {what}; ls /apps shows them, and an address begins with https:// or http://\n");
    for (what, error) in [("ftp://example.com", refused("ftp://example.com")), ("nosuch", refused("nosuch")), (&format!("{longest}a"), "open: the address is too long\n".into())] {
        assert_eq!(run_in(&mut shell, &format!("open {what}")), (1, "".into(), error));
        assert_eq!(shell.tty.outbox().queued(), 0);
    }
}

/// What one command leaves in a file is there for the next.
#[test]
fn input_that_is_shared() {
    check("shared", &[
        ("printf 'id\\nb\\na\\n' > t; { head -n1; sort; } < t; seq 10000 > big; (head -n 1 > /dev/null; wc -l) < big | tr -d ' '", 0, "id\na\nb\n9999\n"),
        ("{ head -n 0; read a; head -n 2; head -c 2; grep -q 7; tail -n +3 | head -n 1; } < big; echo $a", 0, "2\n3\n4\n10\n1\n"),
    ]);
}

/// What the command in the shell does not know is for the program of the same name, never something else.
#[test]
fn options_of_the_programs() {
    check("options", &[
        ("echo x > f; for c in touch stat rmdir id dirname which pwd hostname uptime free sha256sum; do $c -y f 2> /dev/null && echo $c; done; ls", 0, "f\n"),
        ("touch -c nofile; TZ=UTC0 touch -t 200102030405 old; ls; TZ=UTC0 ls -l old | grep -o '2001-02-03 04:05'", 0, "f\nold\n2001-02-03 04:05\n"),
        ("mkdir -p a/b; rmdir -p a/b; ls -d a; seq 1 2 7; seq -w 8 10; [ $(id -u) = $(/usr/bin/id -u) ] && [ $(id -un) = $(/usr/bin/id -un) ] && id -g | grep -c '^[0-9]*$'", 0,
            "1\n3\n5\n7\n08\n09\n10\n1\nls: a: No such file or directory\n"),
        ("date +%Y 2001 > g 2> /dev/null; echo $?; cat g; sleep 0 0; echo $?; date +%% | cat; date \"+$(seq -s ' ' 300 2> /dev/null)\" | grep -c 299", 0, "1\n0\n%\n1\n"),
        ("printf abcdef | tail -c +3; printf '\\na\\nb\\nc\\n' | tail -n -2; seq 5 | head -n -3; echo abcdef | head -c -3; echo; seq 5 | head -2; seq 9 | tail -f -1", 0,
            "cdefb\nc\n1\n2\nabcd\n1\n2\n9\n"),
        ("echo a > in; uniq in out; cat out; printf 'b1\\na2\\n' | sort -k1.2; basename foo-a -a; basename a b c; cd / /; less f f", 1,
            "a\nb1\na2\nfoo\nbasename: needs -a for several paths\ncd: goes to one folder\nless: shows one file\n"),
        ("chmod 755 f; mkdir d; ls -F; realpath -q no/file; echo $?; realpath d/new | grep -o d/new; type -a cat | wc -l | tr -d ' '", 0, "d/\nf*\ng\nin\nold\nout\n1\nd/new\n1\n"),
        ("env -u HOME -u TERM env | grep -cE '^(HOME|TERM)='; shopt -p | grep -c nullglob; shopt -s | grep -c lastpipe", 1, "0\n1\n0\n"),
    ]);
}

#[test]
fn arguments_from_the_input() {
    check("xargs", &[
        ("printf '1 \"2 3\" 4\\\\ 5\\n6' | xargs printf '[%s]'; echo a b c | xargs -n 2; echo | xargs echo none; echo | xargs -r echo none", 0, "[1][2 3][4 5][6]a b\nc\nnone\n"),
        ("printf 'a b\\n c\\n' | xargs -I{} echo '<{}>' {}; printf 'a b\\0c' | xargs -0 -n1 echo; printf a,b | xargs -d, -t echo", 0, "<a b> a b\n<c> c\na b\nc\na b\necho a b\n"),
        ("echo 1 2 | xargs -n1 false; echo $?; echo 1 | xargs nosuch; echo $?; echo f | xargs /bin/echo -n -- ; seq 30000 | xargs | wc -l", 0, "123\n127\n-- f3\nnosuch: not found\n"),
        ("printf 'a \"b c\"\\n\\nd \\ne\\nf\\n' | xargs -L1 printf '<%s>'; echo; printf 'a b\\nc d\\ne\\n' | xargs -L 2 echo; printf '\"a b\" c \\n' | xargs -I_ echo '<_>'", 0,
            "<a><b c><d><e><f>\na b c d\ne\n<a b c >\n"),
        ("printf 'a\\nEND\\nb\\n' | xargs -E END echo; printf 'a b\\nc END d\\ne\\n' | xargs -L1 -E END echo; seq 3 | xargs -n1 -I X echo -X; seq 9 | xargs -s 12 echo", 0,
            "a\na b\nc\n-1\n-2\n-3\n1 2 3\n4 5 6\n7 8 9\n"),
        ("echo \"it's\" | xargs echo; printf 'a\\302\\240b\\r c' | xargs -n1 echo | xxd", 0,
            "00000000: 61c2 a062 0d0a 630a                      a..b..c.\nxargs: a ' without its other one; -0 or -d takes quotes as they are\n"),
    ]);
}

#[test]
fn searching() {
    check("searching", &[
        ("mkdir -p d/e; printf 'one\\nTwo two\\nthree\\n' > d/f; echo two > d/e/g; printf 'two\\0' > d/z", 0, ""),
        ("grep two d/f; grep -c two d/f d/e/g; grep -il TWO d/f d/e/g", 0, "Two two\nd/f:1\nd/e/g:1\nd/f\nd/e/g\n"),
        ("grep -rn two d", 0, "d/e/g:1:two\nd/f:2:Two two\nd/z matches, and is not text\n"),
        ("grep -on 'o\\{0,1\\}[nt]' d/f", 0, "1:on\n2:t\n3:t\n"),
        ("grep -E 'one|three' d/f | grep -F -e e. ; echo $?; grep '(' d/f; grep -E '(' d/f 2> /dev/null; echo $?; grep one nofile d/f; echo $?; grep -q one d/f nofile; echo $?", 0,
            "1\n2\nd/f:one\n2\n0\ngrep: nofile: No such file or directory\ngrep: nofile: No such file or directory\n"),
        ("grep -o '^.' <<< é; grep -c '^...$' <<< $'a\\xe9b'; grep -o 'x.*' <<< $'\\xe9\\xe9x\\xe9' | xxd | cut -c 11-17; [[ a日c =~ ^a(.)c$ ]] && echo ${BASH_REMATCH[1]}; grep -ci É <<< é", 0, "é\n1\n78e9 0a\n日\n1\n"),
        ("grep -w tw d/f; echo two-tw | grep -wo tw; grep -vc e d/f", 0, "tw\n1\n"),
        ("find d; find d -type f -name 'f*'; find d -maxdepth 1 -type d; find . -iname 'E*' -type d", 0, "d\nd/e\nd/e/g\nd/f\nd/z\nd/f\nd\nd/e\n./d/e\n"),
        ("find d ! -type d -name '[gz]' | sort", 0, "d/e/g\nd/z\n"),
        ("find d -type f -size +5c; find nowhere", 1, "d/f\nfind: nowhere: No such file or directory\n"),
    ]);
}

#[test]
fn files() {
    check("files", &[
        ("mkdir a a/b; echo x > a/b/c; echo longer > 'a/d e'; ls a; ls -d a; ls -R a", 0, "b\nd e\na\na:\nb\nd e\n\na/b:\nc\n"),
        ("mkdir a; mkdir a/x/y; mkdir -p a/x/y && ls a/x", 0, "y\nmkdir: a: File exists\nmkdir: a/x/y: No such file or directory\n"),
        ("cp a t; cp -r a t; cat t/b/c; cp -r a t; ls t; cp -r t t/u", 1, "x\na\nb\nd e\nx\ncp: a: is a folder; -r copies it\ncp: t: cannot be copied into itself\n"),
        ("mv t/b/c moved; cat moved; mv moved a t; ls t/a t/moved; mv nothing here", 1, "x\nt/moved\n\nt/a:\nb\nd e\nx\nmv: a: Directory not empty\nmv: nothing: No such file or directory\n"),
        ("rm t; rm -r t; ls; rm -f gone; rm gone; rm -r a", 0, "a\nrm: t: is a folder; -r removes it\nrm: gone: No such file or directory\n"),
        ("printf 12345 > n; ls -l n | cut -d ' ' -f 1,2; ls -S1 . ; stat n | grep -o '5 bytes'", 0, "-rw-r--r-- 5\nn\n5 bytes\n"),
        ("mkdir s; head -c 3000 /dev/zero > s/x; du s; du -h s; sha256sum n", 0, "3       s\n2.9K    s\n5994471abb01112afcc18159f6cc74b4f511b99806da59b3caf5a9c173cacfc5  n\n"),
        ("touch q; [ -f q -a ! -s q ] && echo empty; rmdir s", 1, "empty\nrmdir: s: Directory not empty\n"),
    ]);
}

#[test]
fn what_stays() {
    let mut shell = shell(&folder("what-stays"));
    for name in [".", "..", "./", "a/..", "a/./", "/", "//", "/.", "/tmp/..", "/tmp/../"] {
        assert!(super::files::protect(&shell, name).is_err(), "{name}");
    }
    for name in ["a", "./a", "../a", "/tmp", ".a", "...", ""] {
        assert!(super::files::protect(&shell, name).is_ok(), "{name}");
    }
    assert!(!shell.path("").exists() && shell.path("").is_absolute());
    shell.cwd = "/".into();
    assert!(super::files::protect(&shell, "tmp/..").is_err());
}

#[test]
fn names() {
    check("names", &[
        // An empty name is no file: a variable without a value must not mean the folder one is in.
        ("mkdir p; cd p; echo k > keep; rm -rf \"$NO\"; rm -r ''; mv '' ../away; cp -r '' ../copy; cat keep; cd ..; ls", 0,
            "k\np\nrm: : No such file or directory\nmv: : No such file or directory\ncp: : No such file or directory\n"),
        ("[ -e '' ] || [ -d '' ] || echo none; mkdir -p ''; touch ''; echo x > ''", 1,
            "none\nmkdir: : No such file or directory\ntouch: : No such file or directory\n: No such file or directory\n"),
        ("mkdir -p p/in; cd p/in; rm -r . .. ./; mv . ../../q; rmdir ../in/.; cd ../..; cat p/keep; ls -d p/in", 0, &["k\np/in\n",
            &["rm: .", "rm: ..", "rm: ./", "mv: .", "rmdir: ../in/."].map(|name| format!("{name}: is not to be moved or removed\n")).concat()].concat()),
        ("rmdir p/in; cd p", 0, ""),
        ("cd ''; pwd | grep -o 'p$'; cd ..", 0, "p\n"),
        // A folder that is not there does not become a file that each one replaces.
        ("echo 1 > a; echo 2 > b; for f in a b; do mv $f new/; cp $f new/; done; cat a b; ls", 0,
            "1\n2\na\nb\np\nmv: new/ is not a folder\ncp: new/ is not a folder\nmv: new/ is not a folder\ncp: new/ is not a folder\n"),
        ("mkdir d; cp -r p/. d; cd p; cp -r . ../e; cp a ../d/; cd ..; ls d e; mv e/ f/; cat f/keep", 0, "d:\nkeep\n\ne:\nkeep\nk\ncp: a: No such file or directory\n"),
        ("cp a/ c; mv a/ c; rm -f a/; touch a/ c/; cat a; ls c", 1,
            "1\ncp: a/: Not a directory\nmv: a/: Not a directory\nrm: a/: Not a directory\ntouch: a/: Not a directory\ntouch: c/: No such file or directory\nls: c: No such file or directory\n"),
    ]);
}

#[test]
fn session() {
    check("session", &[
        ("cd nowhere; cd /usr/./bin/..; pwd; cd - > /dev/null; cd -", 0, "/usr\n/usr\ncd: nowhere: No such file or directory\n"),
        ("alias hi='echo hello |'; alias hi; unalias hi; hi", 127, "alias hi='echo hello |'\nhi: not found\n"),
        ("which export; which cat nosuch", 1, "/bin/cat\n"),
        ("TZ=UTC0 date +%Z; TZ=CET-1 date +%z", 0, "UTC\n+0100\n"),
        ("sleep 0.01 && echo ok; sleep 0s", 0, "ok\n"),
        ("printf 'a b  c\\nrest\\n' | { read x y; echo \"$y,$x\"; cat; }", 0, "b  c,a\nrest\n"),
        ("sh -c 'echo $0 $1; exit 4' me you; echo $?", 0, "me you\n4\n"),
        ("jobs -Z", 1, "jobs: no option -Z\n"),
        // What only the program of the same name can do.
        ("find / -maxdepth 0 -user root", 0, "/\n"),
        ("[ 1 -lt 2 -a a != b ] && test ! -e /nowhere && echo yes; [ 1 -lt x ]; [ a", 2, "yes\n[: \"x\" is not a number\n[: needs a ] at the end\n"),
        ("help cut", 0, "cut -d CHARACTER -f LIST | -c LIST  [FILE]..\n"),
    ]);
}

#[test]
fn letters_of_arguments() {
    check("getopts", &[
        ("n() { local OPTIND=1 o; while getopts n: o; do echo n=$OPTARG; done; }; while getopts vf o -vf; do echo $o; n -n 5; done", 0, "v\nn=5\nf\nn=5\n"),
        ("f() { while getopts ab o; do echo $o; break; done; }; OPTIND=1; f -ab; OPTIND=1; f -ab; f -ab", 0, "a\na\nb\n"),
        ("f() { local OPTIND o; while getopts ab o; do echo $o; return; done; }; f -ab; f -ab", 0, "a\na\n"),
        ("OPTIND=1; while getopts ab: o -xab c -b; do echo $o $OPTARG; done; echo $OPTIND", 0, "?\na\nb c\n?\n4\ngetopts: no option -x\ngetopts: -b needs a value\n"),
    ]);
}

#[test]
fn what_a_shell_reads_back() {
    check("declared", &[
        ("export A='x; echo no' B=$'a\\nb' C='q:~/x'; export -p | grep -E ' [ABC]=' > f; cat f; unset A B C; . ./f; printf '[%s]' \"$A\" \"$B\" \"$C\"; env | grep -c '^[ABC]='", 0,
            "declare -x A=x\\;\\ echo\\ no\ndeclare -x B=$'a\\nb'\ndeclare -x C=q:\\~/x\n[x; echo no][a\nb][q:~/x]3\n"),
        ("declare +x A; env | grep -c ^A=; echo $A; declare -i n=3; n=2+2; declare +i n; n=$n+4; echo $n; r=1; declare +r r; r=2; echo $r", 0, "0\nx; echo no\n4+4\n2\n"),
        ("readonly R=1 S; readonly -p | grep ' [ARS]='; declare -x | grep ' [ARSn]='; readonly R; declare -x R; env | grep ^R=; declare +x R; declare +r R", 1,
            "declare -r R=1\ndeclare -r S=''\nR=1\ndeclare: R is readonly\n"),
        ("declare +a A; readonly -f A; local; export -n NO; echo ${NO-unset}; f() { local; local b a=1; local; }; f", 0,
            "unset\ndeclare -- a=1\ndeclare -- b\ndeclare: no option +a\nreadonly: no option -f\nlocal: is only for functions\n"),
        ("f() { local -; set -f; echo $- *; }; touch q; f; echo $- q*; x=5; declare -a x; x+=(6); y=6; declare -A y; echo ${x[@]} ${y[0]}; export QQ RQ; QQ=1; env | grep '^[QR]Q='", 0, "fhB *\nhB q\n5 6 6\nQQ=1\n"),
        ("alias a=\"it's\" 'b;c=d'; alias -- -x=y; alias a -- -x > g; cat g; unalias a; . ./g; alias a", 0, "alias a='it'\\''s'\nalias -- -x='y'\nalias a='it'\\''s'\nalias: b;c is not a name\n"),
        ("trap 'echo \"bye\"' EXIT; trap -p EXIT > t; trap -p ERR; trap 0; trap -p; . ./t; trap - EXIT; cat t; trap -x EXIT", 1, "trap -- 'echo \"bye\"' EXIT\ntrap: no option -x\n"),
    ]);
}

#[test]
fn reading_a_part() {
    check("reading", &[
        ("printf 'hello world\\nmore' | { read -N 12 a b; echo \"[$a][$b]\"; read -N 9; echo $? $REPLY; }", 0, "[hello world\n][]\n1 more\n"),
        ("printf 'x\\ny\\n' > f; { read -t 0 && read a; read b; echo $a $b; } < f; sleep 0.5 | { read -t 0; echo $?; }", 0, "x y\n1\n"),
        ("printf -vx '%s-' 1 2; printf -v y -- %s z; echo $x$y", 0, "1-2-z\n"),
        // No variable holds a zero, which no program could be given.
        ("printf 'a\\0b\\nc\\\\\\0d\\n' > z; { read x; read y; } < z; mapfile -t l < z; printf 'ab\\0c' | { read -N 3 n; /bin/echo $x $y ${l[0]} ${#n}; }", 0, "ab cd ab 3\n"),
        ("printf 'a\\0b c\\0' | while read -rd '' x; do echo $x; done; printf -v x 'a\\0b'; e='a\\0b'; echo ${#x} ${e@E} $'a\\0b'c", 0, "a\nb c\n1 a ac\n"),
    ]);
}

/// What scripts do that bash runs, and this did not.
#[test]
fn as_bash_has_it() {
    check("bash", &[
        ("echo '#!/bin/sh' > x; chmod +x x; which ./x; command -v ./x ./nosuch cat; type ./x; $(which echo) a", 0, "./x\n./x\n/bin/cat\n./x is ./x\na\n"),
        ("[ -x \"$(command -v sort)\" ] && type -t sort echo cd env && type -P cat; command -V cat; (PATH=; command -v sort echo; which sort nosuch)", 1,
            "file\nbuiltin\nbuiltin\nfile\n/bin/cat\ncat is /bin/cat\n/bin/sort\necho\n/bin/sort\n"),
        ("mkdir -p a b; cd a; pushd ../b; dirs -v; pushd +1; popd; pushd; popd -0; dirs; popd; dirs -c", 0,
            "~/b ~/a\n 0  ~/b\n 1  ~/a\n~/a ~/b\n~/b\n~/b\npushd: no other folder\npopd: no other folder\npopd: no other folder\n"),
        ("hash; hash cat eval; hash -r; hash nosuch", 1, "hash: nosuch: not found\n"),
        ("set - a b; echo $#; set -; echo $#; set --; mkdir -p p; echo 'echo sourced $1' > p/in_path; PATH=$PWD/p:$PATH; . in_path x", 0, "2\n2\nsourced x\n"),
        ("printf 'a[b]:c' | tr -d '[:]'; tr '[:nosuch:]' x < /dev/null", 1, "abctr: no such class: [:nosuch:]\n"),
        ("touch p && touch p/ && echo ok; echo x > h/; echo a > m; mv m m; mv m ./m; cat m", 0,
            "ok\na\nh/: is a directory\nmv: m: is that file already\nmv: m: is that file already\n"),
        ("printf '9007199254740993\\n-10\\n9007199254740992\\n1.50\\n01.5\\n-9\\n-0\\nx\\n' | sort -nu", 0, "-10\n-9\n-0\n1.50\n9007199254740992\n9007199254740993\n"),
        ("n=(1 2 3); printf -v 'n[1]' x; read 'n[2]' <<< y; echo ${n[@]}; printf 'éàb' | { read -n1 x; read -N2 y; echo $x $y; }", 0, "1 x y\né àb\n"),
        ("[ ! -a / ] && [ ! -o errexit ] && [ '' -o x ] && ! [ '' -a x ] && shopt -s nullglob && [ a = a ] && echo [ no*thing ]; shopt -u nullglob", 0, "[ ]\n"),
        ("x=\"it's\" y='a b' z=$'a\\nb'; echo ${x@Q} \"${y@Q}\" ${z@Q} ${x@U} ${x@u}; e='a\\tb'; echo \"${e@E}\"; n=x; echo ${!n@Q}", 0, "'it'\\''s' 'a b' $'a\\nb' IT'S It's\na\tb\n'it'\\''s'\n"),
        ("x=hello z=straße; echo ${x^^[!l]} ${x^[h]} ${x^[e]} ${x,,?} \"${x^^[hl]}\" ${z^^}", 0, "HEllO Hello hello hello HeLLo STRAßE\n"),
        ("x=abcb r='[&]'; echo \"${x/b/<&>} ${x//b/\\&\"&\"}\" ${x//b/$r\"$r\"} ${x/#a/&\\\\&} ${x/%/&.}; p='\\*' x='a*b'; echo ${x/$p/-}; [[ xx == $p ]] || [[ '*' == $p ]] && echo y", 0,
            "a<b>cb a&&c&& a[b][&]c[b][&] a\\abcb abcb.\na-b\ny\n"),
        ("printf '%d|' 3.7 12x -0x1fz 019; echo $?; printf \"%'d %x|%g\" 1234567 0xffffffffffffffff 1.5x 2> /dev/null; printf 'a%y'", 1,
            "3|12|-31|1|1\n1234567 ffffffffffffffff|1.5aprintf: 3.7 is not a whole number\nprintf: 12x is not a whole number\nprintf: -0x1fz is not a whole number\nprintf: 019 is not a whole number\nprintf: no format %y\n"),
        ("TZ=UTC printf '%(%F)T|%12(%T)T|%()T\n' 86400 3600 0; for t in -1 -2 ''; do t=$(printf '%(%s)T' $t); ((EPOCHSECONDS - t < 9)) && echo $?; done", 0, "1970-01-02|    01:00:00|00:00:00\n0\n0\n0\n"),
        ("seq 5 > m; { mapfile -t -s 1 -n 2 a; cat; } < m; mapfile -t -O 1 -n 1 a < m; echo ${a[@]} ${#a[@]}", 0, "4\n5\n2 1 2\n"),
        ("x='a b'; declare -ir i3=3; a=(1 'b c'); echo \"${x@A} ${i3@A} ${i3@a} ${a[@]@A} ${a[@]@a}\" [${nosuch@A}${nosuch@a}]; set -- p q; echo ${@@A}", 0,
            "x='a b' declare -ir i3='3' ir declare -a a=([0]=1 [1]=b\\ c) a a []\nset -- 'p' 'q'\n"),
        ("declare -l l=ABÉ; l+=X; declare -u u; read u <<< x; declare -au a=(b c); a+=(d); echo $l $u ${a[@]}; declare -p l; declare +l l; l=A; declare -u l; echo $l; f() { local -u v=in; echo $v; }; f", 0,
            "abéx X B C D\ndeclare -l l=abéx\nA\nIN\n"),
        ("k='p q'; declare -A w=(a 1 $k 2 c); echo ${w[a]} ${w[p q]} ${#w[@]}; w=(x *); echo ${!w[@]} \"${w[x]}\"; w=([a]=1 b)", 1, "1 2 3\nx *\nw: b has no [NAME]= before it\n"),
        ("(exec -a other sh -c 'echo $0'); (exec -a other /usr/bin/env echo $?); exec -a", 1, "other\n0\nexec: -a needs a value\n"),
        ("printf '%b|' '\\101' '\\1010'; echo -e '\\101 \\0101'; printf '%ld %5.1lf %zu\\n' 1 4.5 6", 0, "A|A0|\\101 A\n1   4.5 6\n"),
        ("set -e; set -o | grep -E '^(errexit|xtrace)'; set +o | grep errexit; eval \"$(set +o)\"; echo $-; set -u; eval \"$(set +o)\"; echo $-", 0, "errexit        \ton\nxtrace         \toff\nset -o errexit\nhB\nhuB\n"),
        ("tty; tty -s; echo $?; echo | tty", 1, "not a tty\n1\nnot a tty\n"),
        ("[ $BASHPID = $$ ]; echo $?; ([ $BASHPID = $$ ]; echo $?)", 0, "0\n1\n"),
        ("mkdir -p sub; cd sub; echo 'basename $PWD' > ../where; chmod +x ../where; ../where; sh ../where; sh -c 'basename $PWD'; env | grep -c ^PWD=.*/sub$", 0, "sub\nsub\nsub\n1\n"),
        ("if false; then ${x!}; ${x@Z}; fi; echo ${x@Z}\necho on; echo \"${x!\"}\"}\"", 1, "on\n${x@Z} is not supported\n${x!\"}\"} is not supported\n"),
        ("env -u HOME sh -c 'echo ${HOME-none}'; uptime -p | grep -c minute", 0, "none\n1\n"),
        ("kill -l 15; kill -l TERM 143 0; kill -l 999; ulimit -n 64 && ulimit -n && times | wc -l && complete -F f g && bind x", 0, "TERM\n15\nTERM\nEXIT\nunlimited\n2\nkill: no signal 999\n"),
        // The phone would take an empty path for its root.
        ("rm -rv ''; echo $?", 0, "1\nrm: an empty name, and options that the shell does not know: nothing is done\n"),
    ]);
}
