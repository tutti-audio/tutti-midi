// Node ends with success once it has nothing left to wait for, which a test of a web page that
// hangs brings about. The runner of the tests leaves by `process.exit` when they are done, so node
// gets here only if they are not.
process.on('beforeExit', () => {
    process.stderr.write('a test hangs: node has nothing left to wait for\n');
    process.exit(1);
});
