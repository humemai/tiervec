-- the commands: rebuild with {index, distance}, rebuild with NULL, blocksize, and the commands that do not exist.
CREATE VIRTUAL TABLE t USING vec1(vector, color);
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
INSERT INTO t(rowid, vector, color)
SELECT i, vec1_from_json('[' || ((i * 37) % 101) || ',' || ((i * 53) % 103) || ',' || ((i * 71) % 107) || ']'), CASE i % 2 WHEN 0 THEN 'even' ELSE 'odd' END FROM n;
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
SELECT count(*) FROM t;
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat", distance:"cos"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4) WHERE color = 'even';
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"none", distance:"l2"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{distance:"cos", index:"none"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
INSERT INTO t(cmd, arg) VALUES ('REBUILD', '{INDEX:"FLAT", DISTANCE:"COS"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
-- rebuild with no argument keeps the settings
INSERT INTO t(cmd, arg) VALUES ('rebuild', NULL);
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
INSERT INTO t(cmd) VALUES ('rebuild');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
-- the command in the column vector (the argument of a command, when arg is NULL)
INSERT INTO t(cmd, vector) VALUES ('rebuild', '{index:"flat", distance:"l2"}');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 4);
-- writes after a rebuild
INSERT INTO t(rowid, vector, color) VALUES (100, vec1_from_json('[40,40,41]'), 'new');
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 3);
DELETE FROM t WHERE rowid = 100;
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 3);
-- errors of rebuild
--@differs the message names the extra value `graph` of tiervec
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"hnsw"}');
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat", distance:"dot"}');
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{distance:"cos"}');
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{}');
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat", extra:1}');
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:null}');
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat"');
INSERT INTO t(cmd, arg) VALUES ('rebuild', 'index:flat');
-- the settings survive a failed rebuild
SELECT rowid, distance FROM t(vec1_from_json('[40,40,40]'), 2);
-- other commands
INSERT INTO t(cmd, arg) VALUES ('blocksize', 65536);
INSERT INTO t(cmd, arg) VALUES ('blocksize-min', 65536);
INSERT INTO t(cmd, arg) VALUES ('blocksize', 1);
INSERT INTO t(cmd, arg) VALUES ('blocksize', 'big');
INSERT INTO t(cmd, arg) VALUES ('blocksize', 99999999999);
INSERT INTO t(cmd, arg) VALUES ('blocksize-min', 0);
INSERT INTO t(cmd, arg) VALUES ('blocksize', NULL);
INSERT INTO t(cmd, arg) VALUES ('optimize', 1);
INSERT INTO t(cmd, arg) VALUES ('', 1);
INSERT INTO t(cmd, arg) VALUES ('rebuild ', '{index:"flat"}');
SELECT count(*) FROM t;
-- the command on a table with no row, and the dimension that a rebuild does not fix
CREATE VIRTUAL TABLE e USING vec1(vector);
INSERT INTO e(cmd, arg) VALUES ('rebuild', '{index:"flat", distance:"cos"}');
INSERT INTO e(vector) VALUES (vec1_from_json('[1,0]'));
INSERT INTO e(vector) VALUES (vec1_from_json('[1,0,0]'));
INSERT INTO e(vector) VALUES (vec1_from_json('[0,1]'));
SELECT rowid, distance FROM e(vec1_from_json('[2,1]'), 5);
-- distance and cmd/arg as columns
SELECT cmd, arg FROM t WHERE rowid = 1;
SELECT rowid FROM t WHERE cmd = 'x';
-- a model blob that is not a model
--@differs a model that is not a model: vec1 says how it is malformed, tiervec refuses every model blob
INSERT INTO t(cmd, arg) VALUES ('rebuild', x'0102030405');
--@differs as above
INSERT INTO t(cmd, arg) VALUES ('rebuild', x'');
-- vec1_train
--@differs refused: tiervec has no IVF model; the message says what to use
SELECT vec1_train(vector) FROM t;
--@differs refused, as above
SELECT vec1_train(vector, '{nbucket:4}') FROM t;
--@differs refused, as above
SELECT length(vec1_train(vector, '{nbucket:4, codesize:0, quantizer:"none"}')) > 0 FROM t;
