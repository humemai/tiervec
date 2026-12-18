-- rollback, savepoints, commit: the rows and the search answer as the transaction says.
CREATE VIRTUAL TABLE t USING vec1(vector, color);
INSERT INTO t(rowid, vector, color) VALUES (1, vec1_from_json('[1,0,1]'), 'a');
INSERT INTO t(rowid, vector, color) VALUES (2, vec1_from_json('[2,1,1]'), 'b');
INSERT INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[3,0,2]'), 'c');
BEGIN;
INSERT INTO t(rowid, vector, color) VALUES (4, vec1_from_json('[4,2,1]'), 'd');
DELETE FROM t WHERE rowid = 1;
UPDATE t SET color = 'bb' WHERE rowid = 2;
SELECT rowid, color FROM t ORDER BY rowid;
ROLLBACK;
SELECT rowid, color FROM t ORDER BY rowid;
SELECT rowid FROM t(vec1_from_json('[0,0,0]'), 10);
BEGIN;
INSERT INTO t(rowid, vector, color) VALUES (5, vec1_from_json('[5,1,3]'), 'e');
SAVEPOINT s1;
INSERT INTO t(rowid, vector, color) VALUES (6, vec1_from_json('[6,0,5]'), 'f');
DELETE FROM t WHERE rowid = 2;
SAVEPOINT s2;
UPDATE t SET vector = vec1_from_json('[0,0,1]') WHERE rowid = 3;
ROLLBACK TO s2;
RELEASE s2;
ROLLBACK TO s1;
RELEASE s1;
COMMIT;
SELECT rowid, color, vec1_to_json(vector) FROM t ORDER BY rowid;
SELECT rowid FROM t(vec1_from_json('[0,0,0]'), 10);
-- a statement that fails leaves nothing
BEGIN;
INSERT INTO t(rowid, vector, color) VALUES (7, vec1_from_json('[7,2,2]'), 'g');
INSERT INTO t(rowid, vector, color) VALUES (7, vec1_from_json('[8,0,0]'), 'dup');
INSERT INTO t(rowid, vector, color) VALUES (8, vec1_from_json('[8,0,0,0]'), 'wrong size');
SELECT rowid, color FROM t ORDER BY rowid;
COMMIT;
SELECT rowid, color FROM t ORDER BY rowid;
-- a failed multi-row statement is undone as a whole
INSERT INTO t(rowid, vector, color) VALUES (20, vec1_from_json('[1,1,1]'), 'x'), (21, vec1_from_json('[1,1]'), 'bad');
SELECT count(*) FROM t WHERE rowid >= 20;
INSERT INTO t(rowid, vector, color) SELECT 30 + value, vec1_from_json('[1,1,1]'), 'x' FROM (SELECT 1 AS value UNION ALL SELECT 2) UNION ALL SELECT 99, x'00', 'bad';
SELECT count(*) FROM t WHERE rowid >= 20;
-- rebuild inside a transaction, rolled back
BEGIN;
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat", distance:"cos"}');
SELECT rowid, distance FROM t(vec1_from_json('[1,1,0]'), 3);
ROLLBACK;
SELECT rowid, distance FROM t(vec1_from_json('[1,1,0]'), 3);
-- the table's own rows are searched at once, in the transaction that wrote them (flat and none)
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"none"}');
BEGIN;
INSERT INTO t(rowid, vector, color) VALUES (50, vec1_from_json('[0,0,0]'), 'own');
SELECT rowid FROM t(vec1_from_json('[0,0,0]'), 1);
COMMIT;
SELECT rowid FROM t(vec1_from_json('[0,0,0]'), 1);
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"flat"}');
BEGIN;
INSERT INTO t(rowid, vector, color) VALUES (51, vec1_from_json('[0,0,0.001]'), 'own');
SELECT rowid FROM t(vec1_from_json('[0,0,0.001]'), 1);
COMMIT;
SELECT rowid FROM t(vec1_from_json('[0,0,0.001]'), 1);
-- a savepoint outside a transaction
SAVEPOINT outer1;
INSERT INTO t(rowid, vector, color) VALUES (60, vec1_from_json('[9,9,9]'), 'sp');
ROLLBACK TO outer1;
RELEASE outer1;
SELECT count(*) FROM t WHERE rowid = 60;
-- DROP TABLE and CREATE again in a transaction
BEGIN;
DROP TABLE t;
CREATE VIRTUAL TABLE t USING vec1(vector, color);
INSERT INTO t(vector, color) VALUES (vec1_from_json('[1,2]'), 'new dimension');
COMMIT;
SELECT rowid, color, vec1_to_json(vector) FROM t;
BEGIN;
DROP TABLE t;
ROLLBACK;
SELECT rowid, color FROM t;
